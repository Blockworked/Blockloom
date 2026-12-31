//! A guest beside creatures: it sees every part of their bodies where the
//! host has them, and only the host says what they are.
use super::RemoteServer;
use super::oracle::{Keys, course, paired_with, world};
use super::tests::{open_host_in, open_host_with};
use crate::engine::Engine;
use crate::living::{Living, lock, watch::LivingReport};
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::creature::Plan;
use blockloom_core::creature::body::{Occasion, Wardrobe};
use blockloom_core::creature::recipe::{KitRef, Wears};
use blockloom_core::creature::settle::settle;
use blockloom_core::creature::starters::{Starter, Stuff};
use blockloom_core::living::spec::{CommandSpec, RuleSpec};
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

/// Which of the creature's parts are in the way of a pin's head here.
fn at_point(app: &mut App, at: Vec3) -> Vec<String> {
    use crate::queries::d3::World3;
    use bevy::ecs::system::RunSystemOnce;
    use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryService, QueryShape};
    let ask = move |world: World3| {
        let service = world.service();
        let ask = QueryRequest::Overlap {
            shape: QueryShape::Ball { radius: 0.001 },
            at: at.to_array(),
        };
        let hits = service.run(&ask, &QueryFilter::default(), 64).hits;
        hits.into_iter().map(|hit| hit.actor).collect::<Vec<_>>()
    };
    app.world_mut().run_system_once(ask).unwrap()
}

/// The player this guest moves by itself.
fn walks(guest: &App) -> Option<String> {
    let following = guest.world().resource::<crate::server::Following>();
    following.prediction.predicted().map(str::to_string)
}

/// The guest's own physics has a part where it is drawn, as big as its solid.
fn bumps_as(guest: &mut App, id: &str, solid: &ColliderShape) {
    use bevy::ecs::system::RunSystemOnce;
    // What the player of a guest sweeps through is made fresh before each tick.
    assert!(walks(guest).is_some());
    let fresh = crate::predict::refresh::three;
    guest.world_mut().run_system_once(fresh).unwrap();
    let entity = guest.world().non_send::<Engine>().entities[id];
    let drawn = *guest.world().get::<Transform>(entity).unwrap();
    let stands = move |bodies: rp::ReadRapierContext, all: Query<&rp::RapierRigidBodyHandle>| {
        let bodies = bodies.single().unwrap();
        let body = &bodies.rigidbody_set.bodies[all.get(entity).unwrap().0];
        (body.position().translation, body.position().rotation)
    };
    let (at, turn) = guest.world_mut().run_system_once(stands).unwrap();
    assert!(
        at.distance(drawn.translation) < 0.01,
        "{at} is drawn at {drawn:?}"
    );
    assert!(
        turn.angle_between(drawn.rotation) < 0.05,
        "{turn} is drawn as {drawn:?}"
    );
    let half = match solid {
        ColliderShape::Box { size } => Vec3::from(*size) / 2.0,
        ColliderShape::Sphere { radius } => Vec3::splat(*radius),
        ColliderShape::Capsule { radius, height, .. } => Vec3::new(*radius, height / 2.0, *radius),
        other => panic!("{other:?}"),
    };
    assert!(half.max_element() < 0.3, "{half} of a small creature");
    for way in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
        for (more, there) in [(-0.003, true), (0.003, false), (0.1, false)] {
            let at = at + turn * (way * (half + more));
            let has = at_point(guest, at).iter().any(|hit| hit == id);
            assert_eq!(has, there, "{id} {solid:?} {more} m past its side at {way}");
        }
    }
}

/// A guest, and the motors of its own player.
type Guest = (ControllerState, App);

/// The whole of it with a real kit: painted, baked and read by the host. One guest is
/// there before the body is, and one joins when it stands. Then a leg grows back.
#[test]
fn early_and_late_guests_see_the_baked_look_and_bump_into_its_solid() {
    let dir = tempfile::tempdir().unwrap();
    let (mut project, runner) = course(Mode::ThreeD, 1);
    // Every guest has somebody to walk with.
    let scene = project.active_scene_mut();
    let mut second = scene
        .actors
        .iter()
        .find(|a| a.id == runner)
        .unwrap()
        .clone();
    second.id = "second".into();
    second.components.placement_mut().position[0] = -3.0;
    for component in &mut second.components.0 {
        if let ActorComponent::CharacterMotor { motor } = component {
            motor.player = 2;
        }
    }
    scene.add_actor(second);
    let id = moss(&mut project);
    // Nobody eats or breeds here.
    let keeps = |r: &RuleSpec| r.id.ends_with("_mend") || r.id == "rot";
    project.living.rules.retain(keeps);
    let family = &mut project.living.creatures.as_mut().unwrap().families[0];
    crate::living::bodies::tests::baked::dress(dir.path(), family, [200, 60, 40]);
    let recipe = family.recipe.clone();
    let plan = Plan::grown(&recipe, &recipe.genes()).unwrap();
    let shown = project.clone();
    let mut authority = ControllerState::default();
    let (mut host, _editor, target) = authority.scope(|| open_host_in(&project, dir.path()));
    let join = || {
        let remote = RemoteServer::connect(&target).unwrap();
        let mut motors = ControllerState::default();
        let guest = motors.scope(|| {
            let mut guest = world(shown.clone());
            guest.world_mut().non_send_mut::<Engine>().project_dir = Some(dir.path().into());
            crate::server::follow(&mut guest, remote);
            guest
        });
        (motors, guest)
    };
    // One pace for all, or a guest runs out of steps of its own.
    let mut next = Instant::now();
    let mut turns = |host: &mut App, guests: &mut [Guest], until: &dyn Fn(&App, &App) -> bool| {
        let end = Instant::now() + Duration::from_secs(30);
        while !guests.iter().all(|(_, guest)| until(host, guest)) {
            assert!(
                Instant::now() < end,
                "never caught up: {} bodies on the host of {}, on guests {:?}",
                bodies(host, &shown).len(),
                plan.parts.len(),
                (guests.iter())
                    .map(|(_, g)| (bodies(g, &shown).len(), walks(g)))
                    .collect::<Vec<_>>()
            );
            next += Duration::from_secs_f64(1.0 / 60.0);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            next = next.max(Instant::now());
            authority.scope(|| Keys::default().play(host));
            for (motors, guest) in guests.iter_mut() {
                motors.scope(|| Keys::default().play(guest));
            }
        }
    };
    let whole = |host: &App, guest: &App| {
        let (there, here) = (bodies(host, &shown), bodies(guest, &shown));
        there.len() == plan.parts.len() && there.keys().eq(here.keys()) && walks(guest).is_some()
    };
    let ask = |host: &App, steps: serde_json::Value| {
        let living = host.world().resource::<Living>();
        lock(living.world().unwrap()).ask(CommandSpec {
            from: "game".into(),
            region: "glade".into(),
            who: format!("{id}_1"),
            steps: serde_json::from_value(steps).unwrap(),
            ..Default::default()
        });
    };
    let check = |host: &App, guests: &mut [Guest]| {
        let on_host = host.world().non_send::<Engine>();
        let mut worn = std::collections::BTreeSet::new();
        for actor in bodies(host, &shown).keys() {
            let look = on_host.actor(actor).unwrap().visual().unwrap();
            let Visual::Model { path, .. } = look else {
                panic!("{look:?}")
            };
            assert!(dir.path().join(path).is_file());
            worn.insert(path.clone());
            let solid = &on_host.arrived[actor];
            // The host itself never shows a trunk as a box of one metre either.
            let there = on_host.actor(actor).unwrap();
            let waits = crate::dim3::stand_in(there, Some(solid)).unwrap();
            for (_, guest) in guests.iter_mut() {
                let engine = guest.world().non_send::<Engine>();
                let made = engine.actor(actor).unwrap();
                assert_eq!(made.visual(), Some(look));
                assert_eq!(crate::dim3::stand_in(made, None), Some(waits.clone()));
                bumps_as(guest, actor, solid);
            }
        }
        // Both sides of head, segment, leg, foot, eye and spike.
        assert!(worn.len() >= 8, "{worn:?}");
    };

    let mut guests = vec![join()];
    turns(&mut host, &mut guests, &whole);
    guests.push(join());
    turns(&mut host, &mut guests, &whole);
    assert_ne!(walks(&guests[0].1), walks(&guests[1].1));
    check(&host, &mut guests);

    let old: Vec<String> = bodies(&host, &shown).into_keys().collect();
    ask(
        &host,
        json!([{"do": "hurt", "part": "leg.0r", "amount": "99"}, {"do": "salvage", "heaps": "9"}]),
    );
    let fewer = |host: &App, guest: &App| {
        let (there, here) = (bodies(host, &shown), bodies(guest, &shown));
        there.len() < plan.parts.len() && there.keys().eq(here.keys())
    };
    turns(&mut host, &mut guests, &fewer);
    ask(
        &host,
        json!([{"do": "move", "resource": "nectar", "amount": "20", "to": "them"}, {"do": "mend"}, {"do": "mend"}]),
    );
    turns(&mut host, &mut guests, &whole);
    let new = bodies(&host, &shown)
        .into_keys()
        .filter(|id| !old.contains(id));
    assert_eq!(new.count(), 2, "a leg and its foot");
    // Somebody who only comes now sees the new ones as well.
    drop(guests.remove(0));
    guests.push(join());
    turns(&mut host, &mut guests, &whole);
    check(&host, &mut guests);
}
