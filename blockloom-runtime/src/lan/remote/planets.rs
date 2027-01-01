//! A guest on the host's planet: the same ground after every change, the
//! same sky at the same time, and its own player predicted upright on the
//! side of a ball.
use super::oracle::{Keys, course, paired, paired_with, prediction};
use crate::engine::{Engine, PendingEffects, PhysicsPose};
use crate::planet::Planets;
use bevy::math::DVec3;
use bevy::prelude::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::motor;
use blockloom_core::planet::kernel::doc::{Land, Pull};
use blockloom_core::planet::kernel::motion::{Epoch, Motion, Sky, Turning};
use blockloom_core::planet::{Planet, PlanetSpec, Stands, actor_for};
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use blockloom_core::vm::Effect;

const R: f64 = 300.0;

/// Smooth ground that bends away, with a sky that turns.
fn ball(body: &str, pull: Pull) -> Planet {
    let mut planet = Planet {
        body: body.into(),
        name: body.into(),
        radius: R,
        sea: None,
        air: None,
        clouds: None,
        land: Land {
            continent_height: 0.0,
            basin_depth: 0.0,
            cliffs: 0.0,
            mountains: 0.0,
            mountain_height: 0.0,
            cliff_height: 0.0,
            hill_height: 0.5,
            rough_height: 0.0,
            ..Land::default()
        },
        motion: Motion {
            day: 60.0,
            year: 500.0,
            distance: 1.0e9,
            ..Motion::default()
        },
        ..Planet::default()
    };
    planet.gravity.pull = pull;
    planet.gravity.reach = 200.0;
    planet.gravity.edge = 40.0;
    planet
}

fn stand(project: &mut Project, planet: &Planet, at: [f32; 3], stands: Stands) {
    project.planets.push(planet.clone());
    let mut actor = actor_for(planet);
    actor.components.placement_mut().position = at;
    actor.components.insert(ActorComponent::Planet {
        planet: PlanetSpec {
            body: planet.body.clone(),
            stands,
            ..PlanetSpec::default()
        },
    });
    project.active_scene_mut().add_actor(actor);
}

#[test]
fn a_guest_has_the_hosts_ground_and_the_hosts_sky() {
    let (mut project, _) = course(Mode::ThreeD, 1);
    let (home, moon) = (ball("home", Pull::None), ball("moon", Pull::None));
    stand(&mut project, &home, [0.0, -400.0, 0.0], Stands::Here);
    stand(&mut project, &moon, [0.0; 3], Stands::Sky);
    let (mut authority, mut host, mut guest, mut pace) = paired_with(project);
    let spot = DVec3::new(0.02, 1.0, 0.01).normalize();
    let height = |app: &App| {
        let planets = app.world().resource::<Planets>();
        planets.home().unwrap().ground.height(spot)
    };
    let flat = height(&guest);
    for turn in 0..70 {
        pace();
        // Enough of them for two pages, a few in each step.
        for _ in 0..(if turn < 24 { 3 } else { 0 }) {
            let [x, y, z] = (spot * R - DVec3::Y * 400.0).to_array();
            let args = [x, y, z, 0.25, 20.0].map(serde_json::Value::from).to_vec();
            let verb = "planet_raise".into();
            let actor = "Runner".into();
            let effect = Effect::Verb { actor, verb, args };
            host.world_mut()
                .resource_mut::<PendingEffects>()
                .0
                .push(effect);
        }
        authority.scope(|| Keys::default().play(&mut host));
        Keys::default().play(&mut guest);
    }
    assert!(height(&host) - flat > 15.0, "{} {flat}", height(&host));
    assert_eq!(height(&host), height(&guest));
    let edits = |app: &App| {
        app.world()
            .resource::<Planets>()
            .home()
            .unwrap()
            .edits
            .clone()
    };
    assert_eq!(edits(&host), edits(&guest));
    assert_eq!(edits(&host).all.len(), 72);
    // A guest is a little behind, and shows just what the host had then.
    let of = |app: &App| {
        let planets = app.world().resource::<Planets>();
        (planets.sky.epoch().unwrap(), planets.seen("moon").unwrap())
    };
    let ((now, _), (then, seen)) = (of(&host), of(&guest));
    assert!(
        (0..12).contains(&(now.step - then.step)),
        "{now:?} {then:?}"
    );
    let bodies = [("home", &home), ("moon", &moon)];
    let mover = Turning {
        generation: 1,
        bodies: bodies.map(|(id, p)| (id.into(), p.motion.clone())).into(),
    };
    let mut sky = Sky::default();
    sky.accept(&mover, Epoch::new(then.step, then.rate))
        .unwrap();
    let want = sky.seen_from("home", "moon", 1e15).unwrap();
    let frame = host.world().resource::<Planets>().home().unwrap().frame;
    assert_eq!(seen.at, frame.point(want.at));
}

#[test]
fn a_guest_walks_round_the_side_of_a_ball_as_the_host_has_it() {
    let (mut project, runner) = course(Mode::ThreeD, 1);
    // Only the runner, at the equator, where up is +Z and +X lies along the
    // ground.
    project.active_scene_mut().actors.retain(|a| a.id == runner);
    let home = ball("home", Pull::Even);
    stand(&mut project, &home, [0.0; 3], Stands::Here);
    let place = (project.active_scene_mut().actor_mut(&runner))
        .unwrap()
        .components
        .placement_mut();
    place.position = [0.0, 0.0, R as f32 + 1.6];
    place.rotation = [90.0, 0.0, 0.0];
    let (mut authority, mut host, mut guest, mut pace) = paired(project, 60, 0.02);
    let at = |app: &App| {
        let entity = app.world().non_send::<Engine>().entities[&runner];
        app.world().get::<PhysicsPose>(entity).unwrap().0
    };
    let start = at(&guest).translation;
    let mut worst = 0f32;
    for turn in 0..260 {
        pace();
        let keys = Keys {
            x: if (20..220).contains(&turn) { 1.0 } else { 0.0 },
            jump: (100..130).contains(&turn),
            ..Default::default()
        };
        keys.play(&mut guest);
        if turn > 30 {
            worst = worst.max(prediction(&guest).correction.unwrap_or(0.0));
        }
        authority.scope(|| Keys::default().play(&mut host));
    }
    for _ in 0..40 {
        pace();
        Keys::default().play(&mut guest);
        authority.scope(|| Keys::default().play(&mut host));
    }
    let (there, here) = (at(&host), at(&guest));
    assert!(start.distance(here.translation) > 8.0, "{start} {here:?}");
    assert!(there.translation.distance(here.translation) < 0.02);
    assert!(worst < 0.05, "put right by {worst}");
    assert!(motor::state_of(&runner).unwrap().grounded);
    // Upright where it stands now.
    let up = here.translation.normalize();
    assert!((here.rotation * Vec3::Y).dot(up) > 0.9999);
}
