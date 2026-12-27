use super::*;
use crate::{Grid, Settings, pilot::ActivePilot};

fn camera() -> Value {
    json!({"position":[0.,0.,0.],"viewport_height":720,"fov_y":90.})
}

fn scene() -> World {
    World::new(&Settings {
        streamed: true,
        simulation_chunks: 0,
        vertical_radius: 0,
        member_pixels: 24,
        distant_chunks: 256,
        preset: "empty".into(),
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn size_pivot_and_pixel_hysteresis_work_upward_and_horizontally() {
    let world = scene();
    let view = View::read(&camera()).unwrap();
    let at = Bounds::for_grid(
        &Grid::new([2, 2, 6]).snapshot(),
        0.5,
        [8., 10., 12.],
        assembly::yaw_rotation(std::f32::consts::FRAC_PI_2),
        [0.5, 0.5, 0.5],
    );
    for (actual, expected) in at.centre.into_iter().zip([9., 10., 12.]) {
        assert!((actual - expected).abs() < 1e-5);
    }
    for axis in 0..3 {
        let show = |distance: f64, radius: f64, was_hidden: bool| {
            let mut centre = [0.; 3];
            centre[axis] = distance;
            Bounds { centre, radius }.show(&world, &view, &[], was_hidden)
        };
        assert!(show(28., 1., false));
        assert!(!show(28., 1., true));
        assert!(!show(35., 1., false));
        assert!(show(35., 3., true));
        assert!(show(23., 1., true));
    }
}

#[test]
fn zero_pixels_preserves_distance_and_nearby_interaction_with_range_hysteresis() {
    let mut world = scene();
    world.settings.member_pixels = 0;
    world.settings.distant_chunks = 2;
    let view = View::read(&camera()).unwrap();
    let subject = |x| Bounds {
        centre: [x, 0., 0.],
        radius: 1.,
    };
    assert!(subject(65.).show(&world, &view, &[], false));
    assert!(!subject(66.).show(&world, &view, &[], false));
    assert!(!subject(62.).show(&world, &view, &[], true));
    assert!(subject(58.).show(&world, &view, &[], true));
    world.settings.distant_chunks = 0;
    assert!(subject(41.).show(&world, &view, &[[35., 0., 0.]], true));
    assert!(!subject(41.).show(&world, &view, &[], false));
    world.visible.insert([-2, 0, 0]);
    assert!(subject(-31.5).show(&world, &view, &[], true));
    world.pending.insert([-2, 0, 0]);
    assert!(!subject(-31.5).show(&world, &view, &[], true));
    assert!(subject(-31.5).show(&world, &view, &[], false));
    world.pending.clear();
    world.shift[0] = 32;
    assert!(!subject(-31.5).show(&world, &view, &[], false));
}

#[test]
fn an_occupied_link_protects_the_connected_machine_but_not_an_unrelated_fragment() {
    let mut world = scene();
    for x in 0..3 {
        let at = [x, 1, 1];
        world.grid.set(at, 1);
        assembly::assemble(&mut world, at, at, "", Default::default()).unwrap();
    }
    for member in world.assemblies.values_mut() {
        member.position = [200., 0., 0.];
    }
    for (a, b) in [(1, 2), (2, 3)] {
        world.joints.insert(
            a,
            assembly::AssemblyJoint {
                id: a,
                name: format!("link{a}"),
                a,
                b,
                socket_a: "a".into(),
                socket_b: "b".into(),
                kind: Default::default(),
                enabled: true,
                limit_enabled: false,
                limit_min: 0.,
                limit_max: 0.,
                motor: Default::default(),
            },
        );
    }
    world.fragments.insert(
        1,
        fracture::Fragment {
            id: 1,
            shape_revision: 1,
            grid: world.assemblies[&1].grid.clone(),
            origin: [200., 0., 0.],
            rotation: [0., 0., 0., 1.],
            velocity: [0.; 3],
            angular_velocity: [0.; 3],
        },
    );
    let mut effects = Vec::new();
    world.member_view(&camera(), &[], &mut effects);
    assert_eq!(effects.len(), 4);
    assert!(effects.iter().all(|e| e["visible"] == false));
    effects.clear();
    world.pilot = Some(ActivePilot {
        actor: "pilot".into(),
        guest_epoch: None,
        assembly: 3,
        seat: "cab".into(),
        lease: 1,
        incarnation: 1,
        joint: 2,
        links: vec![],
        anchor: [0.; 3],
        exit: [0.; 3],
        last_seq: 0,
        last_input_tick: 0,
        drive_active: false,
        mode: Default::default(),
        target: 0.,
        stall_ticks: 0,
        blocked: false,
        reason: String::new(),
        timed_out: false,
    });
    world.member_view(&camera(), &[], &mut effects);
    assert_eq!(effects.len(), 3);
    assert!(effects.iter().all(|e| e["visible"] == true));
    assert_eq!(world.hidden_bodies.len(), 1);
    effects.clear();
    world.member_view(&Value::Null, &[], &mut effects);
    assert_eq!(
        effects,
        vec![json!({"effect":"mesh_visibility","visible":true,"name":"fragment/1"})]
    );
    assert!(world.hidden_bodies.is_empty());
}
