//! Research study 452: which of a swept corridor's meshes to collide with.
//! The drawn one has its vertices doubled where a crease or a texture needs
//! them, the solid one is welded. The probe rolls, slides and walks over a
//! flat road ringed every half metre, where any rise, turn or sideways
//! normal is a joint's doing, on three colliders of it and two
//! others without any:
//!
//! - Slab: a single box. Sheet: two triangles.
//! - Drawn: the drawn mesh, no flags.
//! - Welded: the welded mesh, no flags.
//! - Shipped: that with `FIX_INTERNAL_EDGES`, as `physics_install.rs` has it.
//!   Its deck and kerbs run on into each other instead of sharing a corner:
//!   the flag takes a shared one for an edge that sticks out, and lets the
//!   diagonal of a deck triangle trip a crate.

use blockloom_core::corridor::kernel::{Inputs, compile};
use blockloom_core::corridor::{Corridor, Path, Preset};
use blockloom_physics_probes::*;
use rapier3d::control::{CharacterLength, KinematicCharacterController};
use rapier3d::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Arm {
    Slab,
    Sheet,
    Drawn,
    Welded,
    Shipped,
}

const ARMS: [Arm; 5] = [Arm::Slab, Arm::Sheet, Arm::Drawn, Arm::Welded, Arm::Shipped];
const LONG: f32 = 120.0;
/// Metres from ring to ring: far closer than a straight road gets.
const DENSE: f32 = 0.5;
/// The furthest apart a corridor lays them unless told otherwise.
const USUAL: f32 = 8.0;

/// The road runs along -z from the origin, its deck at y 0.
fn road(arm: Arm, step: f32) -> PhysicsWorld {
    if arm == Arm::Slab {
        let mut w = world3();
        w.insert_collider(
            ColliderBuilder::cuboid(3.2, 0.2, LONG / 2.0).translation(Vector::new(
                0.0,
                -0.2,
                -LONG / 2.0,
            )),
            None,
        );
        return w;
    }
    if arm == Arm::Sheet {
        let mut w = world3();
        let at = |x: f32, z: f32| Vector::new(x, 0.0, z);
        let places = vec![at(-3.2, 0.0), at(3.2, 0.0), at(3.2, -LONG), at(-3.2, -LONG)];
        let sheet = ColliderBuilder::trimesh(places, vec![[0, 1, 2], [0, 2, 3]]);
        w.insert_collider(sheet.unwrap(), None);
        return w;
    }
    let mut corridor = Corridor::starter(Preset::Road);
    corridor.source.path = Path::through([[0.0, 0.0, 0.0], [0.0, 0.0, -LONG]]);
    corridor.source.quality.step = step;
    // The deck alone: the paint is drawn and not solid.
    corridor.source.profile.strips.truncate(1);
    let bake = compile(&corridor.source, &Inputs::default()).unwrap();
    let (mut places, mut triangles) = (Vec::new(), Vec::new());
    let mut add = |positions: &[[f32; 3]], indices: &[u32]| {
        let base = places.len() as u32;
        places.extend(positions.iter().map(|p| Vector::new(p[0], p[1], p[2])));
        let corners = indices.as_chunks::<3>().0;
        triangles.extend(corners.iter().map(|t| t.map(|i| i + base)));
    };
    if arm == Arm::Drawn {
        for page in &bake.pages {
            for batch in &page.batches {
                add(&batch.positions, &batch.indices);
            }
        }
    } else {
        add(&bake.solid.positions, &bake.solid.indices);
    }
    let flags = if arm == Arm::Shipped {
        TriMeshFlags::FIX_INTERNAL_EDGES
    } else {
        TriMeshFlags::empty()
    };
    let mut w = world3();
    w.insert_collider(
        ColliderBuilder::trimesh_with_flags(places, triangles, flags).unwrap(),
        None,
    );
    w
}

#[derive(Default, Debug, Clone, Copy)]
struct Ride {
    /// Highest less lowest, in metres.
    bump: f32,
    /// The most it changed how fast it rises in one tick.
    jolt: f32,
    /// Sideways off its line, in metres.
    astray: f32,
    /// Ticks touched by a normal that isn't the deck's.
    ghosts: usize,
    went: f32,
}

fn leans(n: Vector) -> bool {
    let n = n.normalize_or_zero();
    n.x.hypot(n.z) > 0.1
}

fn send(arm: Arm, step: f32, ball: bool) -> Ride {
    let mut w = road(arm, step);
    let half = 0.35;
    let collider = if ball {
        ColliderBuilder::ball(half).friction(0.8)
    } else {
        ColliderBuilder::cuboid(half, half, half)
            .friction(0.0)
            .friction_combine_rule(CoefficientCombineRule::Min)
    };
    // Across the rings and the triangles' own slant at once.
    let way = Vector::new(0.04, 0.0, -1.0).normalize();
    let speed = 12.0;
    let start = Vector::new(-2.0, half + 0.002, -2.0);
    let mut body = RigidBodyBuilder::dynamic()
        .translation(start)
        .linvel(way * speed);
    if ball {
        body = body.angvel(Vector::Y.cross(way) * (speed / half));
    }
    let (body, collider) = w.insert(body, collider);
    run(&mut w, 5);
    let mut out = Ride::default();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut rising = w.bodies[body].linvel().y;
    for _ in 0..500 {
        w.step();
        let b = &w.bodies[body];
        let at = b.translation();
        if at.z < 4.0 - LONG {
            break;
        }
        lo = lo.min(at.y);
        hi = hi.max(at.y);
        out.jolt = out.jolt.max((b.linvel().y - rising).abs());
        rising = b.linvel().y;
        let off = at - start;
        out.astray = out.astray.max((off - way * off.dot(way)).x.abs());
        out.went = off.dot(way);
        let caught = w.contact_pairs_with(collider).any(|pair| {
            pair.manifolds()
                .iter()
                .any(|m| !m.data.solver_contacts.is_empty() && leans(m.data.normal))
        });
        out.ghosts += usize::from(caught);
    }
    out.bump = hi - lo;
    out
}

fn walk(arm: Arm) -> Ride {
    let mut w = road(arm, DENSE);
    sync(&mut w);
    let controller = KinematicCharacterController {
        offset: CharacterLength::Absolute(0.08),
        ..Default::default()
    };
    let shape = SharedShape::capsule_y(0.5, 0.4);
    let way = Vector::new(0.04, 0.0, -1.0).normalize();
    let mut at = Pose::from_translation(Vector::new(-2.0, 0.98, -2.0));
    let start = at.translation;
    let q = w.query_pipeline();
    let step = 5.0 * DT;
    let mut out = Ride::default();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for tick in 0..1300 {
        let mut ghosts = 0;
        let moved = controller.move_shape(
            DT,
            &q,
            shape.as_ref(),
            &at,
            way * step - Vector::Y * 0.02,
            |hit| ghosts += usize::from(leans(hit.hit.normal1)),
        );
        at.translation += moved.translation;
        if tick < 30 {
            continue;
        }
        out.ghosts += ghosts;
        lo = lo.min(at.translation.y);
        hi = hi.max(at.translation.y);
        out.jolt = out.jolt.max((moved.translation.dot(way) - step).abs());
    }
    out.went = (at.translation - start).dot(way);
    out.bump = hi - lo;
    out
}

#[test]
fn a_welded_road_has_no_seam_to_catch_on() {
    let mut rides = Vec::new();
    for arm in ARMS {
        let (ball, crate_, person) = (send(arm, DENSE, true), send(arm, DENSE, false), walk(arm));
        println!("{arm:?}\n  ball   {ball:?}\n  crate  {crate_:?}\n  person {person:?}");
        rides.push((arm, [ball, crate_, person]));
    }
    let of = |arm: Arm| rides.iter().find(|r| r.0 == arm).unwrap().1;
    let ([_, _, plain], sheet) = (of(Arm::Slab), of(Arm::Sheet));
    let [ball, crate_, person] = of(Arm::Shipped);
    for ride in [ball, crate_] {
        assert!(ride.bump < 0.005, "{ride:?}");
        assert!(ride.jolt < 0.01, "{ride:?}");
        assert!(ride.astray < 0.01, "{ride:?}");
        assert_eq!(ride.ghosts, 0, "{ride:?}");
    }
    // Rapier's sweep for fast bodies holds them back a little at each ring, a
    // good quarter at this density, so rings go where the curve needs them.
    for (ball, sheet) in [(true, sheet[0]), (false, sheet[1])] {
        let ride = send(Arm::Shipped, USUAL, ball);
        println!("every {USUAL} m {ride:?}");
        assert!(ride.went > sheet.went * 0.95, "{ride:?} {sheet:?}");
    }
    // The controller stalls now and then on a box as well.
    assert!(
        person.bump <= plain.bump && person.jolt <= plain.jolt + 1e-3,
        "{person:?}"
    );
    assert!(person.went > plain.went * 0.98, "{person:?}");
    // What the welding and the flags are for.
    for arm in [Arm::Drawn, Arm::Welded] {
        assert!(
            of(arm)[1].jolt > 1.0,
            "{arm:?} is clean by itself now: drop the rest"
        );
    }
}
