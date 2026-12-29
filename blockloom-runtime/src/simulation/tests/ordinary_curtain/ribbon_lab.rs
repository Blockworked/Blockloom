//! Replay the editable game's pin and probe paths in an independent, unfolded world.
use super::*;
use blockloom_core::physics::doorway::Side;
use blockloom_core::vm::Event;

#[derive(Resource)]
struct Target(String, Vec3);

fn drive(target: Res<Target>, engine: NonSend<Engine>, mut poses: Query<&mut Transform>) {
    poses
        .get_mut(engine.entities[&target.0])
        .unwrap()
        .translation = target.1;
}

fn unturn(p: Vec3) -> Vec3 {
    Vec3::new(p.z, p.y, 1.35 - p.x)
}

#[test]
#[ignore = "generate ribbon_lab and set BLOCKLOOM_RIBBON_FIXTURES"]
fn feed_press_and_return_match_the_unfolded_ribbon() {
    blockloom_core::init();
    let dir = PathBuf::from(std::env::var_os("BLOCKLOOM_RIBBON_FIXTURES").unwrap());
    let project = GamePack::read(&dir.join("game.pack")).unwrap().project;
    let [cloth, ball, rail, room] = ["Ribbon", "Probe", "Rail", "A"].map(|name| {
        project
            .actors
            .iter()
            .find(|a| a.name == name)
            .unwrap()
            .id
            .clone()
    });
    let mut linked = play(project.clone());
    let mut control = project;
    let origin = unturn(control.actor(&ball).unwrap().placement().position.into());
    let proxy = control.actor_mut(&ball).unwrap();
    // Keep the script so its completion messages still release the rail.
    proxy.components.placement_mut().position = origin.to_array();
    control.actor_mut(&room).unwrap().components.remove("Room");
    let mut flat = play(control);
    flat.insert_resource(Target(ball.clone(), origin))
        .add_systems(
            FixedUpdate,
            drive
                .after(SimStep::Animation)
                .before(SimStep::ClearEffects),
        );
    let mut peak = 0_f32;
    let mut pin = 0_f32;
    let mut gap = 0_f32;
    let mut peak_strain = 0_f32;
    let mut strain_gap = 0_f32;
    let mut actual = 0_f32;
    let mut expected = 0_f32;
    let mut seen = [false; 100];
    let mut deepest = 0_f32;
    let mut max_segments = 0;
    let mut root = None;
    let spec = surface(&linked, &cloth).spec.clone();
    let report = |app: &App| {
        *app.world()
            .get::<crate::cloth::Measurement>(who(app, &cloth))
            .unwrap()
    };
    for tick in 0..850 {
        let key = match tick {
            30 => Some("f"),
            256 => Some("p"),
            445 => Some("w"),
            610 => Some("b"),
            _ => None,
        };
        if let Some(k) = key {
            for app in [&mut linked, &mut flat] {
                app.world_mut()
                    .non_send_mut::<Engine>()
                    .fire(Event::Key(k.into()));
            }
        }
        advance(&mut linked);
        let position = unturn(pose(&linked, &ball).translation);
        flat.world_mut().resource_mut::<Target>().1 = position;
        advance(&mut flat);
        assert!(position.distance(pose(&flat, &ball).translation) < 1e-5);
        let carrier = pose(&linked, &rail).translation;
        assert!(
            carrier.distance(pose(&flat, &rail).translation) < 1e-5,
            "tick {tick}, {carrier} vs {}",
            pose(&flat, &rail).translation
        );
        let a = frame(&linked, &cloth);
        let b = frame(&flat, &cloth);
        assert_eq!(a.side, Some(Side::A));
        assert_eq!(b.side, None);
        assert_eq!(a.tick, b.tick);
        assert_eq!(a.revision, b.revision);
        for (i, (p, q)) in a.current.iter().zip(&b.current).enumerate() {
            peak = peak.max(p.distance(*q));
            seen[i] |= p.x > 0.;
        }
        for &index in &spec.pins {
            let target = Vec3::new(carrier.x + 0.6, 1.58, 0.) + Vec3::from_array(spec.rest(index));
            pin = pin.max(target.distance(a.current[index as usize]));
        }
        let stretch = strain(&spec, &a.current);
        peak_strain = peak_strain.max(stretch);
        strain_gap = strain_gap.max((stretch - strain(&spec, &b.current)).abs());
        gap = gap.max(sphere_depth(&spec.triangles(), &a.current, position, 0.10));
        deepest = deepest.min(a.current[56].z);
        let live = report(&linked);
        max_segments = max_segments.max(live.segments);
        actual += live.normal_impulse;
        expected += report(&flat).normal_impulse;
        let set = physical(&mut linked);
        assert_eq!(set.soft_bodies.len(), 1);
        let (handle, sb) = set.soft_bodies.iter().next().unwrap();
        assert_eq!(*root.get_or_insert(handle), handle);
        assert_eq!(sb.num_particles(), 100);
        assert_eq!(sb.meshes().count(), 2);
        assert_eq!(sb.boundary(), spec.triangles());
    }
    let n = seen.iter().filter(|&&s| s).count();
    eprintln!(
        "Ribbon: {n} particles through, {max_segments} segments max, deflection {deepest}, peak {peak} m, pin {pin} m, penetration {gap} m, strain {peak_strain}, delta {strain_gap}, impulse {actual} vs {expected} N s"
    );
    assert!(n >= 80 && deepest < -0.115);
    assert!(frame(&linked, &cloth).current.iter().all(|p| p.x < 0.));
    assert!(pin < 0.001 && peak < 0.001 && gap < 0.001);
    assert!(peak_strain < 0.05 && strain_gap < 0.01);
    assert!(expected > 0.005 && (actual - expected).abs() < expected * 0.02);
}

#[test]
#[ignore = "generate ribbon_lab --moving and set BLOCKLOOM_SHUTTLE_FIXTURES"]
fn ribbon_shuttle_keeps_the_loaded_sheet_on_its_turning_guide() {
    blockloom_core::init();
    let dir = PathBuf::from(std::env::var_os("BLOCKLOOM_SHUTTLE_FIXTURES").unwrap());
    let game = GamePack::read(&dir.join("game.pack")).unwrap().project;
    let [cloth, ball, rail, gate] = ["Ribbon", "Probe", "Rail", "Swivel"].map(|name| {
        game.actors
            .iter()
            .find(|a| a.name == name)
            .unwrap()
            .id
            .clone()
    });
    let mut app = play(game);
    let spec = surface(&app, &cloth).spec.clone();
    let mut worst_pin = 0_f32;
    let mut worst_gap = 0_f32;
    let mut worst_strain = 0_f32;
    let mut hardware = 0_f32;
    let mut work = 0.;
    let mut loaded = [0.; 2];
    let mut through = [false; 100];
    let mut segment = 0;
    let mut root = None;
    for tick in 0..1390 {
        let key = match tick {
            30 => Some("f"),
            226 => Some("p"),
            1025 => Some("w"),
            1190 => Some("b"),
            _ => None,
        };
        if let Some(k) = key {
            app.world_mut()
                .non_send_mut::<Engine>()
                .fire(Event::Key(k.into()));
        }
        advance(&mut app);
        let doors = app.world().resource::<Doorways3>();
        let (_, motion) = doors.motion().unwrap();
        let leg = motion.segment(doors.elapsed);
        let d = leg.displacement as f32;
        let rotation = Quat::from_rotation_y((d * 3.5).to_radians());
        let shift = Vec3::X * (d * 0.029);
        let origin = Vec3::new(1.35, 1.105, 0.);
        let marker = pose(&app, &gate);
        for point in [Vec3::ZERO, Vec3::X * 0.65, Vec3::Z * 0.98] {
            hardware = hardware.max(
                marker
                    .transform_point(point)
                    .distance(origin + shift + rotation * point),
            );
        }
        let physical = pose(&app, &ball).translation;
        let probe = unturn(origin + rotation.inverse() * (physical - origin - shift));
        let carrier = pose(&app, &rail).translation;
        let a = frame(&app, &cloth);
        for (i, p) in a.current.iter().enumerate() {
            through[i] |= p.x > 0.;
        }
        for &i in &spec.pins {
            let anchor = Vec3::new(carrier.x + 0.6, 1.58, 0.) + Vec3::from_array(spec.rest(i));
            worst_pin = worst_pin.max(anchor.distance(a.current[i as usize]));
        }
        worst_strain = worst_strain.max(strain(&spec, &a.current));
        worst_gap = worst_gap.max(sphere_depth(&spec.triangles(), &a.current, probe, 0.1));
        let report = app
            .world()
            .get::<crate::cloth::Measurement>(who(&app, &cloth))
            .unwrap();
        segment = segment.max(report.segments);
        loaded[usize::from(leg.rate > 0.)] += report.normal_impulse;
        work += report.frame_work.abs() + report.transport_work.abs();
        let set = super::physical(&mut app);
        assert_eq!(set.soft_bodies.len(), 1);
        let (handle, s) = set.soft_bodies.iter().next().unwrap();
        assert_eq!(*root.get_or_insert(handle), handle);
        assert_eq!(s.boundary(), spec.triangles());
    }
    let n = through.iter().filter(|&&s| s).count();
    eprintln!(
        "Ribbon shuttle: {n} through, {segment} segments max, pin {worst_pin} m, marker {hardware} m, penetration {worst_gap} m, strain {worst_strain}, loads {loaded:?} N s, absolute work {work} J"
    );
    assert!(n >= 80 && frame(&app, &cloth).current.iter().all(|p| p.x < 0.));
    assert!(hardware < 0.001 && worst_pin < 0.001 && worst_gap < 0.001);
    assert!(worst_strain < 0.05 && loaded.iter().all(|&j| j > 0.01) && work > 0.001);
}
