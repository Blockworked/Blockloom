//! Draw real Rapier frames through the same clock used by the game cameras.
use super::*;
use crate::doorways3::{
    Doorways3,
    camera::{self, PortalInterval},
};
use crate::server::{ClientInput, ServerLink, ServerTick, SteppedServer};
use crate::simulation::SimStep;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::doorway::Side;
use blockloom_core::project::{Actor, Project};
use blockloom_core::tilemap::{ContinuousPortal, PortalMotion, RoomDoorway3, RoomSpec};
use blockloom_protocol::EditorMessage;
use std::collections::VecDeque;
use std::sync::mpsc::channel;

mod reference;
use reference::{Errors, Instant};
#[cfg(not(target_arch = "wasm32"))]
mod views;

const CLOTH: Vec3 = Vec3::new(-0.12, 0.475, 0.);
const RAIL: Vec3 = Vec3::new(-0.78, 0.475, 0.);
const OUTSIDE: Vec3 = Vec3::new(-12., 0.475, 0.);
const DESTINATION: Vec3 = Vec3::new(20., 0., 0.);
const MOTION: PortalMotion = PortalMotion {
    period: 2.,
    velocity: [0.12, 0.02, -0.03],
    to_velocity: [0.06, 0.13, 0.17],
    angular_velocity: [8., 12., 19.],
    to_angular_velocity: [-15., -26., 28.],
};

fn project() -> Project {
    let mut p = Project::starter("Moving curtain", Mode::ThreeD);
    p.physics.stamp();
    p.world.fixed_rate = 60.;
    p.world.gravity = [0.; 3];
    p.actors.clear();
    for (id, at) in [
        ("hall", -4. * Vec3::X),
        ("studio", DESTINATION + 4. * Vec3::X),
        ("rail", RAIL),
        ("canvas", CLOTH),
        ("outside", OUTSIDE),
    ] {
        let mut actor = Actor::blank(id, Mode::ThreeD);
        actor.id = id.into();
        actor.components.placement_mut().position = at.to_array();
        if matches!(id, "hall" | "studio") {
            let mut room = RoomSpec {
                size: [8.; 2],
                depth: 8.,
                ..default()
            };
            if id == "hall" {
                room.doorway_3d = RoomDoorway3 {
                    to: "studio".into(),
                    size: [2.; 2],
                    continuous: Some(ContinuousPortal {
                        motion: Some(MOTION),
                        ..default()
                    }),
                    ..default()
                };
            }
            actor.components.insert(ActorComponent::Room { room });
        } else if id != "rail" {
            actor.components.insert(ActorComponent::DeformableSurface {
                surface: DeformableSurface {
                    target: "rail".into(),
                    ..default()
                },
            });
        }
        p.add_actor(actor);
    }
    p
}

fn engine() -> Engine {
    blockloom_core::value::register_blockloom_operators();
    let (_, rx) = channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.project = project();
    engine.vm.load(&engine.project);
    engine
}

fn animate(app: &mut App) {
    fn move_rail(engine: NonSend<Engine>, mut poses: Query<&mut Transform>) {
        if !engine.running || engine.paused {
            return;
        }
        if let Some(&rail) = engine.entities.get("rail") {
            let t = (engine.contact_ticks + 1) as f32 / 60.;
            let (s, c) = (std::f32::consts::PI * t).sin_cos();
            poses.get_mut(rail).unwrap().translation =
                RAIL + Vec3::new(0.045 * s, 0., 0.02 * (c - 1.));
        }
    }
    app.add_systems(
        FixedUpdate,
        move_rail
            .after(SimStep::Animation)
            .before(SimStep::ClearEffects),
    );
}

fn who(app: &App, id: &str) -> Entity {
    app.world().non_send::<Engine>().entities[id]
}

fn client(replay: Option<Replay>) -> App {
    let mut app = crate::simulation::headless(engine(), Mode::ThreeD, true);
    if let Some(replay) = replay {
        crate::server::follow(&mut app, replay);
    } else {
        animate(&mut app);
    }
    camera::register_history(&mut app);
    app.init_asset::<StandardMaterial>()
        .init_asset::<Image>()
        .add_systems(
            Update,
            (
                crate::world::interpolate_poses.after(crate::world::rebuild_world),
                camera::read_rooms,
            )
                .chain(),
        )
        .add_systems(PostUpdate, draw);
    app.update();
    for name in ["canvas", "outside"] {
        let actor = who(&app, name);
        app.world_mut()
            .entity_mut(actor)
            .insert(InheritedVisibility::VISIBLE);
    }
    let rail = who(&app, "rail");
    app.world_mut()
        .entity_mut(rail)
        .insert(PoseSmoothing(Interpolation::Extrapolate));
    app
}

fn step(app: &mut App, steps: f64) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        steps / 60.,
    )));
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(doors.stopped.is_none(), "{:?}", doors.stopped);
}

fn interval(app: &App) -> PortalInterval {
    app.world()
        .resource::<Doorways3>()
        .presentation_interval(false)
        .unwrap()
}

#[test]
fn moving_curtain_follows_the_direct_camera_and_pins_across_reversals_and_pause() {
    let mut app = client(None);
    let mut errors = Errors::default();
    let mut retained = None;
    for tick in 1..=122 {
        step(&mut app, if tick == 1 { 1.375 } else { 1. });
        let time = interval(&app);
        let pieces = portal::parts(&app, who(&app, "canvas"));
        assert_eq!(*retained.get_or_insert(pieces), pieces);
        errors.inspect(&app, time, 0.375);
        if tick == 34 {
            for paused in [true, false] {
                app.world_mut().non_send_mut::<Engine>().paused = paused;
                step(&mut app, 0.);
                errors.inspect(&app, time, 1.);
            }
        }
    }
    errors.check("direct");
}

// Exercise the in-process ServerTick payload. The web worker's JSON omits cloth.
struct Replay(VecDeque<Vec<ServerTick>>);

impl ServerLink for Replay {
    fn ticks(&mut self) -> Vec<ServerTick> {
        self.0.pop_front().unwrap_or_default()
    }
    fn send(&mut self, _: ClientInput) {}
    fn editor(&mut self, _: EditorMessage) {}
    fn is_running(&self) -> bool {
        true
    }
}

fn packets() -> Vec<ServerTick> {
    let (_to, inbox) = channel();
    let (outbox, from) = channel();
    let (editor, incoming) = channel();
    let mut server = SteppedServer::new(Mode::ThreeD, 60., incoming, inbox, outbox, animate);
    editor
        .send(EditorMessage::Load {
            project: Box::new(project()),
            dir: None,
        })
        .unwrap();
    editor.send(EditorMessage::Start).unwrap();
    for _ in 0..54 {
        assert!(server.step());
    }
    let ticks: Vec<_> = from
        .try_iter()
        .filter(|t| !t.cloth.is_empty() && t.portal_interval.is_some())
        .collect();
    assert!(ticks.len() >= 50);
    ticks
}

#[test]
fn moving_curtain_keeps_integrated_camera_time_on_idle_coalesced_and_skipped_ticks() {
    let ticks = packets();
    // Consecutive, idle, coalesced, skipped, then consecutive packets again.
    let batches = [
        0..17,
        17..18,
        18..18,
        18..19,
        19..31,
        32..33,
        33..34,
        34..47,
        47..48,
    ];
    let mut app = client(Some(Replay(
        batches.iter().map(|r| ticks[r.clone()].to_vec()).collect(),
    )));
    let mut errors = Errors::default();
    for (i, batch) in batches.into_iter().enumerate() {
        step(&mut app, if i == 0 { 1.25 } else { 1. });
        let latest = &ticks[batch.end - 1];
        let time = latest.portal_interval.unwrap();
        let held = matches!(i, 0 | 2 | 4 | 5 | 7);
        assert_eq!(
            app.world().resource::<RoomViews>().history.held(),
            held,
            "batch {batch:?}"
        );
        let actual = app
            .world()
            .get::<Surface>(who(&app, "canvas"))
            .unwrap()
            .frame
            .as_ref()
            .unwrap();
        let (_, crate::cloth::Update::Solved(received)) =
            latest.cloth.iter().find(|(id, _)| id == "canvas").unwrap()
        else {
            panic!()
        };
        assert!(Arc::ptr_eq(actual, received));
        assert_eq!(
            app.world_mut()
                .query::<&crate::cloth::Body>()
                .iter(app.world())
                .count(),
            0
        );
        errors.inspect(&app, time, if held { 1. } else { 0.25 });
        step(&mut app, 0.);
        errors.inspect(&app, time, if held { 1. } else { 0.25 });
    }
    errors.check("integrated");
}
