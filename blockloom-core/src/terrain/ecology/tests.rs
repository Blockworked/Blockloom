use super::stands::{Land, PATCH, Site, Stands, patch_rect, problems};
use super::survey::{Around, Part, Thing, Water};
use super::*;
use crate::terrain::scatter::{Blade, GrassLayer, Ground, Instance, ScatterLayer, grass_blades};
use crate::terrain::store::{Grid, GridKind};
use crate::terrain::{Heightfield, TerrainLayer, bake_weights, sculpt};
use glam::Vec2;
use std::sync::Arc;

/// A 128 m square of shore: sea along the south edge, a rise to the north.
struct Coast {
    spec: TerrainSpec,
    field: Heightfield,
    splat: Vec<[u8; 4]>,
    masks: Vec<Option<Grid>>,
    around: Around,
}

impl Coast {
    fn new() -> Coast {
        let spec = TerrainSpec {
            size: [128.0, 128.0],
            height: 20.0,
            resolution: 129,
            layers: vec![
                TerrainLayer {
                    name: "Ground".into(),
                    ..TerrainLayer::default()
                },
                TerrainLayer {
                    name: "Path".into(),
                    ..TerrainLayer::default()
                },
            ],
            ..TerrainSpec::default()
        };
        let mut field = Heightfield::flat(129, 0.0);
        for j in 0..129 {
            for i in 0..129 {
                let bumps = sculpt::fbm(i as f32 / 21.0, j as f32 / 21.0, 3) * 0.03;
                let k = field.index(i, j);
                field.samples[k] = 0.5 * (1.0 - j as f32 / 128.0) + bumps;
            }
        }
        Coast {
            spec,
            field,
            splat: vec![[255, 0, 0, 0]; 129 * 129],
            masks: Vec::new(),
            around: Around {
                waters: vec![Water {
                    name: "Sea".into(),
                    level: 2.0,
                }],
                wind: [1.0, 0.0],
                ..Around::default()
            },
        }
    }

    fn layer(mut self, name: &str, rules: Vec<EcologyRule>, more: ScatterLayer) -> Coast {
        self.spec.scatter.push(ScatterLayer {
            name: name.into(),
            rules,
            clumping: 0.0,
            slope: [0.0, 90.0],
            sink: 0.0,
            ..more
        });
        self
    }

    /// Paints the path along X at a place.
    fn path(&mut self, z: f32, half: f32) {
        for j in 0..129 {
            for i in 0..129 {
                let on = (j as f32 - 64.0 - z).abs() <= half;
                self.splat[j * 129 + i] = if on { [0, 255, 0, 0] } else { [255, 0, 0, 0] };
            }
        }
    }

    fn with<T>(&self, run: impl FnOnce(&Site) -> T) -> T {
        let shape = self.spec.shape();
        let weights = bake_weights(&self.field, &shape, &self.spec.layers, Some(&self.splat));
        let none = vec![None; 16];
        let spots = vec![None; 16];
        run(&Site {
            spec: &self.spec,
            ground: Ground {
                field: &self.field,
                shape: &shape,
                weights: Some(&weights),
                holes: None,
            },
            scatter_maps: &none,
            grass_maps: &none,
            masks: &self.masks,
            spots: &spots,
            around: &self.around,
        })
    }

    fn grow(&self, before: Option<&Stands>) -> Stands {
        self.with(|site| Stands::grow(site, before))
    }

    fn all(&self, layer: usize) -> Vec<Instance> {
        self.grow(None).instances(layer).copied().collect()
    }
}

fn dense(density: f32, spacing: f32) -> ScatterLayer {
    ScatterLayer {
        density,
        spacing,
        radius: 0.2,
        scale: [1.0, 1.0],
        seed: 9,
        ..ScatterLayer::default()
    }
}

fn boulder(x: f32, z: f32, radius: f32) -> Thing {
    Thing {
        actor: "b".into(),
        name: "Boulder".into(),
        corridor: false,
        parts: vec![Part {
            a: [x, z],
            b: [x, z],
            radius,
        }],
    }
}

fn at(i: &Instance) -> Vec2 {
    Vec2::new(i.position[0], i.position[2])
}

fn rocks() -> ScatterLayer {
    ScatterLayer {
        radius: 1.0,
        scale: [0.7, 1.6],
        ..dense(1.0, 6.0)
    }
}

/// Rocks, shelter behind them, and grass, all of it by rules.
fn grove() -> Coast {
    let mut coast = Coast::new()
        .layer("Rocks", vec![], rocks())
        .layer(
            "Ferns",
            vec![
                EcologyRule::preset(RulePreset::Shelter, "Rocks"),
                EcologyRule {
                    source: RuleSource::Actor,
                    effect: RuleEffect::Grow,
                    ..EcologyRule::preset(RulePreset::Shelter, "Boulder")
                },
                EcologyRule::preset(RulePreset::KeepOff, "Rocks"),
                EcologyRule::preset(RulePreset::PathEdge, "Path"),
            ],
            dense(40.0, 1.0),
        )
        .layer(
            "Wrack",
            vec![EcologyRule::preset(RulePreset::Debris, "Sea")],
            dense(100.0, 0.8),
        );
    coast.path(-20.0, 1.5);
    coast.around.things.push(boulder(10.0, 10.0, 2.0));
    coast.spec.grass.push(GrassLayer {
        density: 4.0,
        layer: -1,
        rules: vec![
            EcologyRule::preset(RulePreset::PathEdge, "Path"),
            EcologyRule::preset(RulePreset::KeepOff, "Rocks"),
        ],
        ..GrassLayer::default()
    });
    coast
}

#[test]
fn shelter_grows_behind_rocks_and_not_before_them() {
    let coast = Coast::new().layer("Rocks", vec![], rocks()).layer(
        "Ferns",
        vec![EcologyRule::preset(RulePreset::Shelter, "Rocks")],
        dense(40.0, 1.0),
    );
    let rocks = coast.all(0);
    let (mut lee, mut windward) = (0, 0);
    for fern in coast.all(1) {
        for rock in &rocks {
            let off = at(&fern) - at(rock);
            if off.y.abs() < 0.8 * rock.scale && off.x.abs() < rock.scale + 2.5 {
                if off.x > rock.scale {
                    lee += 1;
                } else if off.x < -rock.scale {
                    windward += 1;
                }
            }
        }
    }
    assert!(lee > 4 * windward.max(1), "{lee} behind, {windward} before");
}

#[test]
fn understory_stays_near_trees_and_debris_near_the_tide() {
    let coast = Coast::new()
        .layer(
            "Trees",
            vec![],
            ScatterLayer {
                radius: 0.3,
                ..dense(0.6, 9.0)
            },
        )
        .layer(
            "Ferns",
            vec![EcologyRule::preset(RulePreset::Understory, "Trees")],
            dense(40.0, 1.0),
        )
        .layer(
            "Wrack",
            vec![EcologyRule::preset(RulePreset::Debris, "Sea")],
            dense(100.0, 0.8),
        );
    let (trees, ferns, wrack) = (coast.all(0), coast.all(1), coast.all(2));
    assert!(ferns.len() > 200 && wrack.len() > 100);
    for fern in &ferns {
        let near = trees
            .iter()
            .map(|t| at(t).distance(at(fern)) - 0.3 * t.scale);
        let near = near.fold(f32::MAX, f32::min);
        assert!((0.5 - 3.0..=7.0).contains(&near), "{near} m from a tree");
    }
    for piece in &wrack {
        let up = piece.position[1] - 2.0;
        assert!((0.25..=1.05).contains(&up), "{up} m over the sea");
    }
}

#[test]
fn one_rule_follows_every_layer_of_a_kind() {
    let sparse = |seed| ScatterLayer {
        seed,
        ..dense(0.3, 9.0)
    };
    let coast = Coast::new()
        .layer("Trees: tall", vec![], sparse(1))
        .layer("Trees: low", vec![], sparse(2))
        .layer(
            "Ferns",
            vec![EcologyRule::preset(RulePreset::Understory, "Trees*")],
            dense(40.0, 1.0),
        );
    let ferns = coast.all(2);
    for trees in [coast.all(0), coast.all(1)] {
        let under = |t: &&Instance| ferns.iter().any(|f| at(t).distance(at(f)) < 4.0);
        assert_eq!(trees.iter().filter(under).count(), trees.len());
    }
}

#[test]
fn growth_clusters_along_a_whole_log() {
    let log = ScatterLayer {
        radius: 0.4,
        length: 8.0,
        ..dense(0.2, 20.0)
    };
    let coast = Coast::new().layer("Logs", vec![], log).layer(
        "Moss",
        vec![
            EcologyRule {
                amount: 1.0,
                ..EcologyRule::preset(RulePreset::Cluster, "Logs")
            },
            EcologyRule::preset(RulePreset::KeepOff, "Logs"),
        ],
        dense(300.0, 0.5),
    );
    let (logs, moss) = (coast.all(0), coast.all(1));
    assert!(!logs.is_empty() && moss.len() > 50);
    let mut ends = 0;
    for tuft in &moss {
        let layer = &coast.spec.scatter[0];
        let near = logs
            .iter()
            .map(|l| survey::instance_part(layer, l).distance(at(tuft)))
            .fold(f32::MAX, f32::min);
        assert!((0.0..2.4).contains(&near), "{near} m from a log");
        let middle = logs.iter().map(|l| at(l).distance(at(tuft)));
        ends += usize::from(middle.fold(f32::MAX, f32::min) > 3.0);
    }
    assert!(ends * 5 > moss.len(), "only {ends} by the ends");
}

#[test]
fn plants_thin_and_shrink_towards_a_path() {
    let mut coast = Coast::new().layer(
        "Shrubs",
        vec![EcologyRule::preset(RulePreset::PathEdge, "Path")],
        dense(100.0, 1.0),
    );
    coast.path(0.0, 1.0);
    let mut bands = [(0usize, 0.0f32); 4];
    for shrub in coast.all(0) {
        let off = (at(&shrub).y.abs() - 1.0).max(0.0);
        let band = [0.3, 1.8, 3.3].iter().filter(|edge| off > **edge).count();
        bands[band].0 += 1;
        bands[band].1 += shrub.scale;
    }
    let size = |k: usize| bands[k].1 / bands[k].0.max(1) as f32;
    assert_eq!(bands[0].0, 0, "on the path: {bands:?}");
    // The two middle bands are as wide as each other.
    assert!(bands[1].0 * 2 < bands[2].0, "{bands:?}");
    assert!(size(1) < size(2) && size(2) < size(3), "{bands:?}");
    assert_eq!(size(3), 1.0);
}

#[test]
fn rules_run_in_order_and_switch_off_without_moving_anything() {
    let clear = EcologyRule {
        to: 2.0,
        fade: 0.0,
        ..EcologyRule::preset(RulePreset::KeepOff, "Rocks")
    };
    let grow = EcologyRule {
        side: RuleSide::Around,
        effect: RuleEffect::Grow,
        ..EcologyRule::preset(RulePreset::Shelter, "Rocks")
    };
    let made = |rules: Vec<EcologyRule>| {
        Coast::new()
            .layer("Rocks", vec![], rocks())
            .layer("Ferns", rules, dense(40.0, 1.0))
    };
    let beside = |coast: &Coast| {
        let rocks = coast.all(0);
        let ferns = coast.all(1);
        let within = |f: &&Instance| rocks.iter().any(|r| at(r).distance(at(f)) < r.scale + 1.9);
        ferns.iter().filter(within).count()
    };
    assert_eq!(beside(&made(vec![grow.clone(), clear.clone()])), 0);
    assert!(beside(&made(vec![clear.clone(), grow.clone()])) > 10);

    let bare = made(vec![]).all(1);
    let mut off = made(vec![grow.clone(), clear.clone()]);
    off.spec.ecology.enabled = false;
    assert_eq!(off.all(1), bare);
    let muted = |mut rule: EcologyRule| {
        rule.enabled = false;
        rule
    };
    assert_eq!(made(vec![muted(grow), muted(clear.clone())]).all(1), bare);
    // A rule only ever takes away or adds: what stays has not moved.
    let fewer = made(vec![clear]).all(1);
    assert!(fewer.len() < bare.len());
    assert!(fewer.iter().all(|f| bare.contains(f)));
}

#[test]
fn a_rule_looks_only_at_layers_above_it() {
    let coast = Coast::new()
        .layer(
            "Ferns",
            vec![EcologyRule::preset(RulePreset::Understory, "Rocks")],
            dense(5.0, 1.0),
        )
        .layer("Rocks", vec![], rocks());
    let found = problems(&coast.spec, &coast.around);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].2, "Rocks comes after Ferns: move Rocks above it");
    // It counts for nothing, and says so, rather than emptying the layer.
    assert!(!coast.all(0).is_empty());
    let stands = coast.grow(None);
    let said = coast.with(|site| stands.explain(site, LayerRef::Scatter { layer: 0 }, [0.0; 2]));
    let step = said.unwrap().steps.into_iter().find(|s| s.rule == Some(0));
    assert!(step.unwrap().says.starts_with("Skipped. Rocks comes after"));
}

#[test]
fn masks_hold_growth_and_keep_ground_clear() {
    let mut coast = Coast::new().layer(
        "Ferns",
        vec![EcologyRule {
            of: "Glade".into(),
            ..EcologyRule::preset(RulePreset::Painted, "Glade")
        }],
        dense(50.0, 1.0),
    );
    let mask = |name: &str, keep_clear| EcologyMask {
        name: name.into(),
        map: name.into(),
        keep_clear,
    };
    coast.spec.ecology.masks = vec![mask("Glade", false), mask("Camp", true)];
    let painted = |is: &dyn Fn(f32, f32) -> bool| {
        let mut bytes = Vec::new();
        for j in 0..129 {
            for i in 0..129 {
                let on = is(i as f32 - 64.0, j as f32 - 64.0);
                bytes.push(if on { 255 } else { 0 });
            }
        }
        Some(Grid {
            kind: GridKind::Mask8,
            side: 129,
            bytes,
        })
    };
    coast.masks = vec![
        painted(&|x, z| Vec2::new(x, z).length() < 20.0),
        painted(&|x, _| x > 0.0),
    ];
    let ferns = coast.all(0);
    assert!(ferns.len() > 100);
    for fern in &ferns {
        assert!(
            at(fern).length() < 21.0 && at(fern).x < 0.6,
            "{:?}",
            at(fern)
        );
    }
    let stands = coast.grow(None);
    let said = coast
        .with(|site| stands.explain(site, LayerRef::Scatter { layer: 0 }, [10.0, 0.0]))
        .unwrap();
    assert!(!said.stands && said.verdict.contains("Camp keeps everything clear"));
}

#[test]
fn patches_meet_without_seams_in_any_order() {
    let coast = grove();
    let stands = coast.grow(None);
    let shape = coast.spec.shape();
    for layer in 0..3 {
        // Whole is the same as patch by patch: nothing twice, nothing lost.
        let mut all: Vec<_> = stands.instances(layer).copied().collect();
        let count = all.len();
        assert!(count > 5, "layer {layer} has {count}");
        all.sort_by(|a, b| {
            at(a)
                .x
                .total_cmp(&at(b).x)
                .then(at(a).y.total_cmp(&at(b).y))
        });
        all.dedup_by(|a, b| at(a) == at(b));
        assert_eq!(all.len(), count);
        for (index, patch) in stands.scatter[layer].iter().enumerate() {
            let place = [index as i32 % 4, index as i32 / 4];
            let (lo, hi) = patch_rect(&shape, place);
            for i in patch.instances.iter() {
                let p = at(i);
                assert!(p.x >= lo[0] && p.x < hi[0] && p.y >= lo[1] && p.y < hi[1]);
            }
        }
    }
    // Grass cells laid last to first hold what one sweep holds.
    coast.with(|site| {
        let rules = stands.grass_rules(0);
        let grass = &coast.spec.grass[0];
        let lay = |lo, hi| grass_blades(&site.ground, grass, rules, None, lo, hi, usize::MAX);
        let key = |b: &Blade| (b.root.map(f32::to_bits), b.height.to_bits());
        let mut whole: Vec<_> = lay([-64.0; 2], [64.0; 2]).iter().map(key).collect();
        let mut cells = Vec::new();
        for z in (0..4).rev() {
            for x in (0..4).rev() {
                let lo = [x, z].map(|v| v as f32 * PATCH - 64.0);
                cells.extend(lay(lo, lo.map(|v| v + PATCH)).iter().map(key));
            }
        }
        whole.sort_unstable();
        cells.sort_unstable();
        assert!(whole.len() > 10_000);
        assert_eq!(whole, cells);
    });
}

fn same(a: &Stands, b: &Stands) -> bool {
    a.scatter == b.scatter && a.grass_sums == b.grass_sums
}

#[test]
fn an_edit_places_again_only_what_it_reaches() {
    let before = grove();
    let old = before.grow(None);
    assert_eq!(old.kept, 0);
    let again = before.grow(Some(&old));
    assert_eq!((again.placed, again.kept), (0, old.placed));

    // The boulder rolls three metres.
    let mut moved = grove();
    moved.around.things = vec![boulder(13.0, 10.0, 2.0)];
    let partly = moved.grow(Some(&old));
    assert!(same(&partly, &moved.grow(None)), "kept patches are stale");
    let changed = |a: &Stands, b: &Stands| {
        let mut far = 0.0f32;
        for (one, other) in a.scatter.iter().flatten().zip(b.scatter.iter().flatten()) {
            for i in one
                .instances
                .iter()
                .filter(|i| !other.instances.contains(i))
            {
                far = far.max(at(i).distance(Vec2::new(11.5, 10.0)));
            }
        }
        far
    };
    assert!(partly.placed <= 12, "{} placed again", partly.placed);
    let far = changed(&partly, &old).max(changed(&old, &partly));
    assert!(far > 0.0 && far < 14.0, "{far} m away");

    // The path moves four metres south.
    let mut repainted = grove();
    repainted.path(-16.0, 1.5);
    let partly = repainted.grow(Some(&old));
    assert!(
        same(&partly, &repainted.grow(None)),
        "kept patches are stale"
    );
    assert!(partly.kept > partly.placed, "{} kept", partly.kept);
    for (one, other) in partly
        .scatter
        .iter()
        .flatten()
        .zip(old.scatter.iter().flatten())
    {
        for i in one
            .instances
            .iter()
            .filter(|i| !other.instances.contains(i))
        {
            assert!((-26.0..-10.0).contains(&at(i).y), "{:?}", at(i));
        }
    }
    // And back again is where it was.
    assert!(same(&before.grow(Some(&partly)), &old));
}

#[test]
fn a_reason_agrees_with_what_stands_there() {
    let coast = grove();
    let stands = coast.grow(None);
    let (mut full, mut empty) = (0, 0);
    coast.with(|site| {
        for layer in 0..3u32 {
            let all: Vec<_> = stands.instances(layer as usize).collect();
            for n in 0..400 {
                let p = [(n % 20) as f32 * 6.1 - 58.0, (n / 20) as f32 * 6.1 - 58.0];
                let said = stands
                    .explain(site, LayerRef::Scatter { layer }, p)
                    .unwrap();
                let found = all
                    .iter()
                    .find(|i| i.position[0] == said.at[0] && i.position[2] == said.at[2]);
                assert_eq!(said.stands, found.is_some(), "{said:?}");
                if let Some(found) = found {
                    assert_eq!(said.size, found.scale);
                    assert!(said.roll < said.chance);
                    full += 1;
                } else {
                    assert!(said.verdict.starts_with("Empty: "), "{}", said.verdict);
                    empty += 1;
                }
                let last = said.steps.last().unwrap();
                assert!((last.chance - said.chance).abs() < 1e-6, "{said:?}");
                // Where no luck would have done, the step that left none is
                // to blame, not the layer's own density.
                if let Some(step) = said.steps.iter().find(|s| s.decided)
                    && said.chance < 5e-4
                {
                    assert!(step.chance <= 5e-4, "{said:?}");
                }
            }
        }
    });
    assert!(full > 50 && empty > 50, "{full} full, {empty} empty");
}

#[test]
fn a_terrain_without_rules_saves_as_it_did() {
    let spec = TerrainSpec {
        scatter: vec![ScatterLayer::default()],
        grass: vec![GrassLayer::default()],
        ..TerrainSpec::default()
    };
    assert!(!spec.has_ecology());
    let saved = serde_json::to_value(&spec).unwrap();
    assert!(saved.get("ecology").is_none());
    for list in ["scatter", "grass"] {
        for word in ["rules", "length"] {
            assert!(saved[list][0].get(word).is_none(), "{word} in {list}");
        }
    }
    let mut ruled = grove().spec;
    ruled.normalize();
    let text = serde_json::to_string(&ruled).unwrap();
    let back: TerrainSpec = serde_json::from_str(&text).unwrap();
    assert!(back.has_ecology());
    assert_eq!(back, ruled);
}

#[test]
fn renaming_a_layer_keeps_its_followers() {
    let mut spec = grove().spec;
    spec.rename_in_rules(RuleSource::Layer, "Rocks", "Stones");
    assert_eq!(spec.scatter[1].rules[0].of, "Stones");
    assert_eq!(spec.grass[0].rules[1].of, "Stones");
    assert_eq!(spec.scatter[1].rules[3].of, "Path");
}

#[test]
fn edits_keep_order_and_names_or_say_why_not() {
    let mut spec = grove().spec;
    let ferns = LayerRef::Scatter { layer: 1 };
    let mut edit = |edit: EcologyEdit| spec.edit_ecology(&edit).map(|()| spec.clone());
    let made = edit(EcologyEdit::AddMask {
        name: "Camp".into(),
        keep_clear: true,
    });
    assert!(made.unwrap().ecology.masks[0].keep_clear);
    let twice = edit(EcologyEdit::AddMask {
        name: "Camp".into(),
        keep_clear: false,
    });
    assert_eq!(twice.unwrap_err(), "Camp is taken: pick another name");
    edit(EcologyEdit::AddRule {
        layer: ferns,
        preset: RulePreset::Painted,
        of: "Camp".into(),
        at: Some(0),
    })
    .unwrap();
    let renamed = edit(EcologyEdit::SetMask {
        mask: 0,
        name: Some("Glade".into()),
        keep_clear: None,
    });
    assert_eq!(renamed.unwrap().scatter[1].rules[0].of, "Glade");
    let held = edit(EcologyEdit::RemoveMask { mask: 0 });
    assert_eq!(
        held.unwrap_err(),
        "Ferns follows Glade: remove that rule first"
    );
    let moved = edit(EcologyEdit::MoveRule {
        layer: ferns,
        rule: 0,
        to: 2,
    });
    assert_eq!(moved.unwrap().scatter[1].rules[2].of, "Glade");
    edit(EcologyEdit::RemoveRule {
        layer: ferns,
        rule: 2,
    })
    .unwrap();
    edit(EcologyEdit::RemoveMask { mask: 0 }).unwrap();
    let named = edit(EcologyEdit::RenameLayer {
        layer: LayerRef::Scatter { layer: 0 },
        name: "Stones".into(),
    });
    assert_eq!(named.unwrap().scatter[1].rules[0].of, "Stones");
    // The inspector changes a name in place, and its followers go along.
    let before = spec.clone();
    spec.layers[1].name = "Trail".into();
    spec.follow_renames(&before);
    assert_eq!(spec.scatter[1].rules[3].of, "Trail");
}

#[test]
fn a_land_read_from_nowhere_grows_flat() {
    let spec = grove().spec;
    let land = Land::load(None, &spec, Around::default());
    let stands = Stands::grow(&land.site(), None);
    assert!(stands.instances(0).count() > 20);
    let _ = Arc::new(stands);
}
