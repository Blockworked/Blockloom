//! Both Rapier contexts stay installed for a live 2D/3D switch.
use super::*;
use bevy_rapier2d::prelude as flat;
use bevy_rapier3d::prelude as solid;
use blockloom_core::scene::BodyKind;

#[derive(Resource, Default)]
struct Steps([u32; 2]);

fn start() -> App {
    let mut p = Project::starter("Dimension switch", Mode::ThreeD);
    let first = p.active_scene.clone();
    p.add_scene("Stage", Some(Mode::TwoD));
    for scene in &mut p.scenes {
        let mut actor = Actor::blank("Drop", scene.world.mode);
        actor.id = "drop".into();
        let mut body = actor.physics();
        body.body = BodyKind::Dynamic;
        actor.components.set_physics(body);
        scene.actors = vec![actor];
        scene.world.gravity = [0., -9.81, 0.];
    }
    p.active_scene = first;
    p.scenes[0].name = "Workshop".into();
    let mut app = headless_built(p, Mode::ThreeD, None);
    app.init_resource::<Steps>().add_systems(
        FixedUpdate,
        (
            (|mut n: ResMut<Steps>| n.0[0] += 1).in_set(flat::PhysicsSet::StepSimulation),
            (|mut n: ResMut<Steps>| n.0[1] += 1).in_set(solid::PhysicsSet::StepSimulation),
        ),
    );
    for _ in 0..8 {
        app.update();
    }
    app
}

fn counts(app: &mut App) -> [usize; 2] {
    let world = app.world_mut();
    [
        world
            .query::<&flat::RapierRigidBodySet>()
            .single(world)
            .unwrap()
            .bodies
            .len(),
        world
            .query::<&solid::RapierRigidBodySet>()
            .single(world)
            .unwrap()
            .bodies
            .len(),
    ]
}

fn verify(app: &mut App, mode: Mode, expected: [usize; 2]) {
    assert_eq!(app.world().resource::<Dimension>().0, mode);
    assert_eq!(counts(app), expected);
    let y = |app: &App| {
        let w = app.world();
        let entity = w.non_send::<Engine>().entities["drop"];
        w.get::<crate::engine::PhysicsPose>(entity)
            .unwrap()
            .0
            .translation
            .y
    };
    let start = y(app);
    app.world_mut().resource_mut::<Steps>().0 = [0; 2];
    for _ in 0..5 {
        app.update();
    }
    assert!(y(app) < start, "{mode:?} at {start} now {}", y(app));
    assert_eq!(
        app.world().resource::<Steps>().0,
        expected.map(|n| n as u32 * 5)
    );
}

#[test]
fn switching_dimensions_flushes_the_previous_context_and_wakes_the_next() {
    let mut app = start();
    verify(&mut app, Mode::ThreeD, [0, 1]);
    for _ in 0..2 {
        for (destination, mode, expected) in [
            ("Stage", Mode::TwoD, [1, 0]),
            ("Workshop", Mode::ThreeD, [0, 1]),
        ] {
            let mut errors = Vec::new();
            crate::world::request_scene_switch(
                &mut app.world_mut().non_send_mut::<Engine>(),
                "drop",
                destination,
                "none",
                &mut errors,
            );
            assert!(errors.is_empty());
            for _ in 0..12 {
                app.update();
            }
            verify(&mut app, mode, expected);
        }
    }
}

#[test]
fn a_body_in_the_other_context_can_enter_and_leave_during_play() {
    let mut app = start();
    verify(&mut app, Mode::ThreeD, [0, 1]);
    let other = app
        .world_mut()
        .spawn((
            Transform::default(),
            GlobalTransform::default(),
            flat::RigidBody::Dynamic,
            flat::Collider::ball(0.1),
            flat::Velocity::linear(Vec2::X),
        ))
        .id();
    app.update();
    assert_eq!(counts(&mut app), [1, 1]);
    assert!(app.world().get::<Transform>(other).unwrap().translation.x > 0.);
    app.world_mut().despawn(other);
    for _ in 0..3 {
        app.update();
    }
    verify(&mut app, Mode::ThreeD, [0, 1]);
}
