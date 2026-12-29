use super::*;

const YAW: f32 = 37.;

struct Run {
    app: App,
    map: Transform,
    vault: bool,
    crossing: usize,
    peak: f32,
    balance: f32,
    contact: f32,
    load: f32,
    spin: f32,
    velocity: Vec3,
    identity: Option<(SoftBodyHandle, u32, Vec3)>,
}

impl Run {
    fn new(i: u32, offset: Vec3, velocity: Vec3, paired: bool, mask: u32) -> Self {
        let spec = DeformableSurface {
            target: "ball".into(),
            pins: vec![i],
            mask,
            ..free_sheet()
        };
        let (mut project, map) = rooms(&spec, 60, 0., paired.then_some(YAW));
        let at = ORIGIN + Vec3::from(spec.rest(i)) + offset;
        let vault = paired && at.x > 0.;
        let mut ball = ball(
            "ball",
            if vault { map.transform_point(at) } else { at },
            0.05,
            0.42,
        );
        ball.components.placement_mut().rotation[1] = 31. + if vault { YAW - 90. } else { 0. };
        project.add_actor(ball);
        let mut app = play(project);
        launch(
            &mut app,
            "ball",
            if vault {
                map.rotation * velocity
            } else {
                velocity
            },
        );
        Self {
            app,
            map,
            vault,
            velocity,
            crossing: 0,
            peak: 0.,
            load: 0.,
            spin: 0.,
            balance: 0.,
            contact: 0.,
            identity: None,
        }
    }

    fn advance(&mut self) -> (Vec3, Vec3) {
        advance(&mut self.app);
        let entity = who(&self.app, "ball");
        let doors = self.app.world().resource::<Doorways3>();
        if let Some(cut) = doors.receipts.get(&entity) {
            self.crossing += 1;
            assert_eq!(cut.side, if self.vault { Side::B } else { Side::A });
            self.vault = !self.vault;
        }
        let map = if self.vault {
            self.map
        } else {
            Transform::IDENTITY
        };
        self.contact += measurement(&self.app).normal_impulse;
        let load = measurement(&self.app).anchor_impulse;
        self.load = self.load.max(load.length());
        let set = physical(&mut self.app);
        let (key, sheet) = set.soft_bodies.iter().next().unwrap();
        let rb = &set.bodies[set.entity2body()[&entity]];
        assert_eq!(sheet.particle_attachments().len(), 1);
        let pin = &sheet.particle_attachments()[0];
        let id = (key, pin.particle, pin.local_anchor);
        assert_eq!(*self.identity.get_or_insert(id), id);
        let socket = *rb.position() * pin.local_anchor;
        let mapped = map.transform_point(sheet.particle_position(pin.particle as usize));
        self.peak = self.peak.max(mapped.distance(socket));
        let inv = map.rotation.inverse();
        let angular = inv * rb.angvel();
        self.spin = self.spin.max(angular.length());
        let total = momentum(sheet) + inv * rb.linvel() * rb.mass();
        self.balance = self.balance.max(total.distance(self.velocity * rb.mass()));
        (load, angular)
    }
}

fn pair(i: u32, offset: Vec3, velocity: Vec3, transfers: usize, mask: u32) {
    let mut a = Run::new(i, offset, velocity, false, mask);
    let mut b = Run::new(i, offset, velocity, true, mask);
    let (mut peak, mut impulse, mut spin) = (0_f32, 0_f32, 0_f32);
    let (mut total_a, mut total_b) = (Vec3::ZERO, Vec3::ZERO);
    for _ in 0..30 {
        let (j, v) = a.advance();
        let (k, w) = b.advance();
        total_a += j;
        total_b += k;
        impulse = impulse.max(j.distance(k));
        spin = spin.max(v.distance(w));
        for (p, q) in frame(&a.app, "cloth")
            .current
            .iter()
            .zip(&frame(&b.app, "cloth").current)
        {
            peak = peak.max(p.distance(*q));
        }
    }
    eprintln!(
        "pin {i} passed {} times, path {peak} m, socket {} m, balance {} N s, load {} N s, delta {impulse} N s, sum {total_a} vs {total_b}, spin {} difference {spin}",
        b.crossing, b.peak, b.balance, b.load, b.spin
    );
    assert_eq!(b.crossing, transfers);
    assert!(a.peak < 0.001 && b.peak < 0.001 && peak < 0.001);
    assert!(a.balance < 1e-4 && b.balance < 1e-4);
    assert!(b.spin > 0.01 && b.load > 1e-5);
    assert!(total_a.length() > 1e-5 && total_a.distance(total_b) < 0.02 * total_a.length());
    let (s, _) = dynamics(&mut b.app, "ball");
    assert_eq!(s.particle_attachments()[0].frame().is_some(), b.vault);
    let p = momentum(s);
    eprintln!(
        "pin contact {} vs {}, momentum {p} vs load {total_b}",
        a.contact, b.contact
    );
    if mask == 0 {
        assert_eq!(b.contact, 0.);
        assert!(total_b.distance(p) < 1e-4);
    } else {
        assert!(a.contact > 0. && (b.contact - a.contact).abs() < 0.02 * a.contact);
    }
}

#[test]
fn two_way_pin_on_a_spinning_actor_in_the_other_room() {
    pair(90, Vec3::X * 0.12, Vec3::Z * 0.3, 0, 0);
}

#[test]
fn the_rigid_pin_owner_can_cross_in_either_direction() {
    pair(50, Vec3::Y * 0.11, Vec3::X * 0.38, 1, 0);
    pair(60, Vec3::Y * 0.11, Vec3::NEG_X * 0.38, 1, 0);
}

#[test]
fn a_rotating_carrier_also_pushes_against_the_fabric() {
    pair(50, Vec3::Y * 0.11, Vec3::X * 0.38, 1, u32::MAX);
}

#[test]
fn kinematic_rail_hands_each_pin_off_without_a_target_jump() {
    let spec = DeformableSurface {
        target: "ball".into(),
        ..default()
    };
    let (mut project, map) = rooms(&spec, 60, 0., Some(YAW));
    let from = ORIGIN + Vec3::Y * 0.12;
    let mut rail = ball("ball", from, 0.04, 0.2);
    rail.components.set_physics(Physics {
        body: BodyKind::Kinematic,
        mass: None,
        ..rail.physics()
    });
    project.add_actor(rail);
    let mut app = play(project);
    app.insert_resource(Target(from)).add_systems(
        FixedUpdate,
        move_ball
            .after(SimStep::Animation)
            .before(SimStep::ClearEffects),
    );
    let mut far = false;
    let mut seen = 0;
    let mut peak = 0_f32;
    let mut speed = 0_f32;
    for t in 0..=100 {
        let dx = 0.0049 * (50. - (t as f32 - 50.).abs());
        let point = from + Vec3::X * dx;
        app.world_mut().resource_mut::<Target>().0 = if far {
            map.transform_point(point)
        } else {
            point
        };
        advance(&mut app);
        let actor = who(&app, "ball");
        if let Some(r) = app.world().resource::<Doorways3>().receipts.get(&actor) {
            assert_eq!(r.side, if far { Side::B } else { Side::A });
            far = !far;
            seen += 1;
        }
        let sb = dynamics(&mut app, "ball").0;
        for &id in &spec.pins {
            let expected = ORIGIN + Vec3::from(spec.rest(id)) + Vec3::X * dx;
            let p = &sb.particles()[id as usize];
            peak = peak.max(p.position().distance(expected));
            speed = speed.max(p.velocity().length());
        }
    }
    eprintln!("kinematic rail transfers {seen}, max error {peak} m, max speed {speed} m/s");
    assert_eq!(seen, 2);
    assert!(peak < 0.001 && speed < 0.3);
}
