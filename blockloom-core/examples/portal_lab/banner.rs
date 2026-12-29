//! Ride a braking deck while a turning doorway pulls a loaded pennant taut.
use super::*;
use blockloom_core::{physics::cloth::DeformableSurface, tilemap::PortalMotion};

// Leave room for the outer hem to swing while the opening travels the other way.
const RAIL: [f32; 3] = [1.1, 3.54, 1.04];
const OVERHANG: f32 = 0.12;
const ANGLE: f32 = 52.;

fn glide(key: &str, delay: f64, seconds: f64, end: [f32; 3]) -> Vec<K> {
    let mut steps = vec![K::WhenKeyPressed { key: key.into() }];
    if delay > 0. {
        steps.push(K::Wait {
            duration: Value::number(delay),
        });
    }
    let [x, y, z] = end.map(|v| Value::number(v.into()));
    steps.push(K::Glide {
        x,
        y,
        z,
        seconds: Value::number(seconds),
        easing: Default::default(),
    });
    steps
}

pub(super) fn install(project: &mut Project) -> Result<(), String> {
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene.world.fixed_rate = 60.;
    let launch = scene
        .actors
        .iter_mut()
        .find(|a| a.name == "Launch")
        .unwrap();
    let mut room = launch.components.room().unwrap().clone();
    room.doorway_3d.continuous.as_mut().unwrap().motion = Some(PortalMotion {
        period: 8.,
        velocity: [0.044, 0., 0.],
        to_angular_velocity: [0., 1.7, 0.],
        ..Default::default()
    });
    launch.components.insert(ActorComponent::Room { room });
    let [x, y, z] = RAIL;
    let home = [x, y + 0.046, z];
    // The bar straddles the plane. Its pivot and the pin binding stay in Launch.
    let mut guide = block("Rail", "#FFD279", [1.84, 0.065, 0.065], home);
    guide.components.placement_mut().rotation[1] = ANGLE;
    script(&mut guide, glide("e", 0., 1.45, [x, home[1], OVERHANG]));
    script(&mut guide, glide("q", 0.85, 1.45, home));
    let rail = scene.add_actor(guide);
    scene.set_rigidbody(
        &rail,
        RigidbodySpec {
            body_type: BodyType::Kinematic,
            interpolation: Interpolation::Interpolate,
            ..Default::default()
        },
        &library,
    )?;
    scene.add_collider(&rail, ColliderSpec::from_look(), &library)?;
    let mut surface = DeformableSurface {
        grid: [14, 14],
        size: [1.75, 1.98],
        target: rail,
        color: "#FF733D".into(),
        ..Default::default()
    };
    surface.pins = surface.top();
    surface.validate()?;
    let mut fabric = Actor::blank("Pennant", Mode::ThreeD);
    fabric.components.remove("Look");
    let pose = fabric.components.placement_mut();
    pose.position = RAIL;
    pose.rotation[1] = ANGLE;
    fabric
        .components
        .insert(ActorComponent::DeformableSurface { surface });
    scene.add_actor(fabric);

    // Strike the far half from the outside of the lane. The ball stays in Landing.
    let frame = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
    let turn = Quat::from_rotation_y(ANGLE.to_radians());
    let probe_at = |offset| {
        let local = Vec3::new(x, y, OVERHANG) + turn * Vec3::new(0.61, -1.34, offset);
        (Vec3::X * 20. + frame * local).to_array()
    };
    let home = probe_at(0.29);
    let mut probe = Actor::new(
        "Plunger",
        Visual::Sphere {
            color: "#57D9FD".into(),
            radius: 0.14,
        },
    );
    probe.components.placement_mut().position = home;
    script(&mut probe, glide("e", 1.50, 0.76, probe_at(-0.045)));
    script(&mut probe, glide("q", 0., 0.76, home));
    let id = scene.add_actor(probe);
    scene.set_rigidbody(
        &id,
        RigidbodySpec {
            body_type: BodyType::Kinematic,
            interpolation: Interpolation::Interpolate,
            ..Default::default()
        },
        &library,
    )?;
    scene.add_collider(&id, ColliderSpec::from_look(), &library)?;
    Ok(())
}
