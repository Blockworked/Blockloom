//! A guest beside creatures: it sees every part of their bodies where the
//! host has them, and only the host says what they are.
use super::RemoteServer;
use super::oracle::{course, paired_with, world};
use super::tests::open_host_with;
use crate::engine::Engine;
use crate::living::{Living, lock, watch::LivingReport};
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::creature::Plan;
use blockloom_core::creature::body::{Occasion, Wardrobe};
use blockloom_core::creature::recipe::{KitRef, Wears};
use blockloom_core::creature::settle::settle;
use blockloom_core::creature::starters::{Starter, Stuff};
use blockloom_core::living::spec::CommandSpec;
use blockloom_core::physics::controller::ControllerState;
use blockloom_core::physics::spec::ColliderShape;
use blockloom_core::project::Project;
use blockloom_core::scene::{Mode, Visual};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Actors of creatures, by id, and where each stands.
fn bodies(app: &App, project: &Project) -> BTreeMap<String, Vec3> {
    let engine = app.world().non_send::<Engine>();
    let authored = |id: &str| project.active_scene().actors.iter().any(|a| a.id == id);
    (engine.entities.iter())
        .filter(|(id, _)| !authored(id))
        .filter_map(|(id, entity)| {
            Some((
                id.clone(),
                app.world().get::<Transform>(*entity)?.translation,
            ))
        })
        .collect()
}

/// One whole crawler that stays where it is.
fn moss(project: &mut Project) -> String {
    let id = settle(
        &mut project.living,
        Starter::Crawler,
        "Moss",
        &Stuff::default(),
        None,
    )
    .unwrap();
    project.living.clock.tick_millis = 100;
    let region = &mut project.living.regions[0];
    (region.radius, region.spread) = (25.0, 2.0);
    let families = &mut project.living.creatures.as_mut().unwrap().families;
    families[0].starts[0].grown = 99;
    families[0].starts[0].count = 1;
    families[0].recipe.mind.moods.clear();
    id
}

#[test]
fn a_guest_sees_whole_bodies_and_decides_nothing_about_them() {
    let (mut project, _) = course(Mode::ThreeD, 1);
    let id = moss(&mut project);
    let shown = project.clone();
    let (mut authority, mut host, mut guest, mut pace) = paired_with(project);
    let mut turns = |host: &mut App, guest: &mut App, many: usize| {
        for _ in 0..many {
            pace();
            authority.scope(|| host.update());
            guest.update();
        }
    };
    turns(&mut host, &mut guest, 120);
    let parts = |host: &App| {
        let living = host.world().resource::<Living>();
        let world = lock(living.world().expect("the host runs it"));
        world.creatures().unwrap().all[&0].parts.len()
    };
    let whole = parts(&host);
    assert!(whole > 10);
    let (there, here) = (bodies(&host, &shown), bodies(&guest, &shown));
    assert!(here.len() >= whole, "{} of {whole}", here.len());
    assert_eq!(
        there.keys().collect::<Vec<_>>(),
        here.keys().collect::<Vec<_>>()
    );
    for (actor, at) in &there {
        assert!(
            (*at - here[actor]).length() < 0.6,
            "{actor} {at} {}",
            here[actor]
        );
    }

    // Every part looks the same there and can be bumped into. What moves it
    // stayed with the host.
    let looks = |app: &App| {
        let engine = app.world().non_send::<Engine>();
        let mut seen = Vec::new();
        for id in there.keys() {
            let actor = engine.actor(id).unwrap();
            seen.push((id.clone(), actor.visual().cloned().unwrap()));
        }
        seen
    };
    assert_eq!(looks(&host), looks(&guest));
    let engine = guest.world().non_send::<Engine>();
    for id in there.keys() {
        let made = &engine.actor(id).unwrap().components;
        assert_eq!(made.colliders().count(), 1);
        assert_eq!(made.constraints().count(), 0);
        assert!(made.character_motor().is_none());
    }

    // The host's world takes a leg off. The guest's own process has no world
    // to ask, and is told nothing of it.
    {
        let living = host.world().resource::<Living>();
        lock(living.world().unwrap()).ask(CommandSpec {
            from: "game".into(),
            region: "glade".into(),
            who: format!("{id}_1"),
            steps: serde_json::from_value(
                json!([{"do": "hurt", "part": "leg.0l", "amount": "99"}, {"do": "salvage", "heaps": "9"}]),
            )
            .unwrap(),
            ..Default::default()
        });
    }
    turns(&mut host, &mut guest, 60);
    assert!(parts(&host) < whole);
    let (there, here) = (bodies(&host, &shown), bodies(&guest, &shown));
    assert_eq!(
        there.keys().collect::<Vec<_>>(),
        here.keys().collect::<Vec<_>>()
    );
    assert!(guest.world().resource::<Living>().world().is_none());
    assert!(guest.world().resource::<LivingReport>().report.is_none());
}

/// STAND-IN looks: files that don't exist, for every part of any kit.
struct Models;

impl Wardrobe for Models {
    fn wear(&self, on: &Occasion) -> Result<Visual, String> {
        Ok(Visual::Model {
            path: format!("{}.glb", on.slot),
            tint: "#ffffff".into(),
            scale: [1.0; 3],
            animation: String::new(),
        })
    }
}

/// A model says nothing about how big it is, so a guest is told the solid
/// too: one that was there when the body came, and one that joins later.
#[test]
fn a_guest_can_bump_into_a_worn_part() {
    let (mut project, _) = course(Mode::ThreeD, 1);
    moss(&mut project);
    let recipe = &mut project.living.creatures.as_mut().unwrap().families[0].recipe;
    recipe.kit = Some(KitRef {
        family: "marsh".into(),
        profile: "Smooth".into(),
        digest: "a".repeat(64),
    });
    for part in &mut recipe.parts {
        part.wears = Some(Wears {
            slot: part.id.clone(),
            function: "Support".into(),
        });
    }
    let plan = Plan::grown(recipe, &recipe.genes()).unwrap();
    let recipe = recipe.clone();
    let shown = project.clone();
    let mut authority = ControllerState::default();
    let (mut host, _editor, target) =
        authority.scope(|| open_host_with(&project, Default::default()));
    let join = || {
        let remote = RemoteServer::connect(&target).unwrap();
        let mut guest = world(shown.clone());
        crate::server::follow(&mut guest, remote);
        guest
    };
    let mut turns = |host: &mut App, guests: &mut [App], until: &dyn Fn(&App, &App) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !guests.iter().all(|guest| until(host, guest)) {
            assert!(Instant::now() < end, "a guest never caught up");
            for _ in 0..2 {
                authority.scope(|| host.update());
            }
            for guest in guests.iter_mut() {
                guest.update();
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    let same = |host: &App, guest: &App| {
        let (there, here) = (bodies(host, &shown), bodies(guest, &shown));
        there.len() >= plan.parts.len() && there.keys().eq(here.keys())
    };
    let mut guests = vec![join()];
    turns(&mut host, &mut guests, &same);
    // The bodies come anew in their looks, before the eyes of the first.
    let old = bodies(&host, &shown);
    host.world_mut()
        .resource_mut::<Living>()
        .dress(Arc::new(Models));
    let anew = |host: &App, guest: &App| {
        same(host, guest) && !bodies(host, &shown).keys().any(|id| old.contains_key(id))
    };
    turns(&mut host, &mut guests, &anew);
    guests.push(join());
    turns(&mut host, &mut guests, &anew);

    let on_host = host.world().non_send::<Engine>();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    for id in bodies(&host, &shown).keys() {
        let look = on_host.actor(id).unwrap().visual().unwrap();
        let Visual::Model { path, .. } = look else {
            panic!("{look:?}")
        };
        *by_name.entry(path.clone()).or_default() += 1;
        let part = recipe.part(path.trim_end_matches(".glb")).unwrap();
        let sizes: Vec<_> = (plan.parts.iter())
            .filter(|p| p.part == part)
            .map(|p| p.size.map(|n| n as f32 / 1000.0))
            .collect();
        for guest in &guests {
            let engine = guest.world().non_send::<Engine>();
            let made = engine.actor(id).unwrap();
            assert_eq!(made.visual(), Some(look));
            let mut solids = made.components.colliders().filter_map(|c| c.shape());
            let shape = solids.next().expect("a solid");
            let size = match shape {
                ColliderShape::Box { size } => *size,
                ColliderShape::Sphere { radius } => [radius * 2.0; 3],
                ColliderShape::Capsule { radius, height, .. } => {
                    [radius * 2.0, *height, radius * 2.0]
                }
                other => panic!("{other:?}"),
            };
            let near = |a: &[f32; 3]| (0..3).all(|n| (a[n] - size[n]).abs() < 1e-4);
            assert!(sizes.iter().any(near), "{path}: {size:?} of {sizes:?}");
            assert_eq!(Some(shape), on_host.arrived.get(id));
            // It is in the guest's physics, as big as that.
            let entity = engine.entities[id];
            let world = guest.world();
            let hangs = world.get::<Children>(entity);
            let all = hangs.into_iter().flatten().chain([&entity]);
            let all: Vec<_> = all.filter_map(|e| world.get::<rp::Collider>(*e)).collect();
            assert_eq!(all.len(), 1, "{path}");
            let half = all[0].raw.compute_local_aabb();
            let half = half.half_extents();
            assert!((half.x * 2.0 - size[0]).abs() < 1e-3, "{path}: {half:?}");
        }
    }
    assert_eq!(
        by_name.values().sum::<usize>(),
        plan.parts.len(),
        "{by_name:?}"
    );
}
