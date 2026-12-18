//! Ledger row: voxel colliders (research study 087, VOXEL floor collision).
//!
//! VOXEL turns its render mesh into collision today: one greedy-quad trimesh
//! per 32-cubed section and per glowing material, with no trimesh flags. So a
//! floor has a collider seam at every section edge and around every glowing
//! block. The probe asks whether those seams catch a character, a sliding crate
//! or a rolling ball at Blockloom's speeds, and whether Parry's `Voxels` shape
//! (one per section, neighbour states combined) removes them without breaking
//! the character controller. Four arms over the same cells:
//!
//! - A: today, greedy trimesh per section and per material group, no flags.
//! - B: A plus `FIX_INTERNAL_EDGES | MERGE_DUPLICATE_VERTICES`.
//! - C: one `Voxels` per section, states combined with its neighbours.
//! - D: one `Voxels` for the whole floor, the seam-free oracle.
//!
//! The fixture is a 96 by 96 one-cell floor in 3 by 3 sections of 32 cells, a
//! row of glowing cells across z = 48 and one removable cell at (70, 0, 70).
//! Shaped cells (slabs, stairs) are left out: `Voxels` only holds whole cubes.
//! A second fixture adds a wall, a ledge and cells touching along one edge, to
//! check the flags never let anything through.

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use blockloom_physics_probes::*;
use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::parry::query::{DefaultQueryDispatcher, QueryDispatcher};
use rapier3d::parry::shape::Voxels;
use rapier3d::prelude::*;

const SECTION: i32 = 32;
const SIDE: i32 = 96;
const GLOW_Z: i32 = 48;
const HOLE: [i32; 3] = [70, 0, 70];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Arm {
    /// One cuboid under the whole floor: the controller on a perfect plane.
    Slab,
    Today,
    Flags,
    Sections,
    Whole,
}

const ARMS: [Arm; 4] = [Arm::Today, Arm::Flags, Arm::Sections, Arm::Whole];

/// The cells: true where solid, with the glowing row as its own material.
#[derive(Clone)]
struct Cells {
    solid: HashSet<[i32; 3]>,
}

impl Cells {
    fn floor() -> Self {
        let mut solid = HashSet::new();
        for x in 0..SIDE {
            for z in 0..SIDE {
                solid.insert([x, 0, z]);
            }
        }
        Self { solid }
    }

    fn has(&self, c: [i32; 3]) -> bool {
        self.solid.contains(&c)
    }

    /// 0 for the lit group, 1 for the glowing row: one mesh each, as `chunk_name` does.
    fn group(c: [i32; 3]) -> u8 {
        u8::from(c[2] == GLOW_Z)
    }

    fn in_section(&self, s: [i32; 3]) -> Vec<[i32; 3]> {
        let mut v: Vec<_> = self
            .solid
            .iter()
            .copied()
            .filter(|c| (0..3).all(|i| c[i].div_euclid(SECTION) == s[i]))
            .collect();
        v.sort();
        v
    }

    fn sections(&self) -> Vec<[i32; 3]> {
        let mut s: Vec<_> = self
            .solid
            .iter()
            .map(|c| c.map(|v| v.div_euclid(SECTION)))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        s.sort();
        s
    }
}

/// The greedy-quad trimesh of one section and one material group, in the
/// section's frame: visible faces only, neighbours read across sections, faces
/// of one group on one plane merged into rectangles row by row (the rule
/// `plugins/voxel/src/mesher.rs` follows for plain cubes).
fn section_trimesh(cells: &Cells, s: [i32; 3], group: u8) -> Option<(Vec<Vector>, Vec<[u32; 3]>)> {
    let origin = s.map(|v| v * SECTION);
    let mut verts = Vec::new();
    let mut tris = Vec::new();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for sign in [-1i32, 1] {
            // plane -> set of (u, v) local cells with a visible face there.
            let mut planes: BTreeMap<i32, HashSet<[i32; 2]>> = BTreeMap::new();
            for c in cells.in_section(s) {
                if Cells::group(c) != group {
                    continue;
                }
                let mut n = c;
                n[axis] += sign;
                if cells.has(n) {
                    continue;
                }
                let local = [c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]];
                let plane = local[axis] + i32::from(sign > 0);
                planes
                    .entry(plane)
                    .or_default()
                    .insert([local[u], local[v]]);
            }
            for (plane, mut mask) in planes {
                for b in 0..SECTION {
                    for a in 0..SECTION {
                        if !mask.contains(&[a, b]) {
                            continue;
                        }
                        let mut w = 1;
                        while mask.contains(&[a + w, b]) {
                            w += 1;
                        }
                        let mut h = 1;
                        while (a..a + w).all(|x| mask.contains(&[x, b + h])) {
                            h += 1;
                        }
                        for y in b..b + h {
                            for x in a..a + w {
                                mask.remove(&[x, y]);
                            }
                        }
                        let base = verts.len() as u32;
                        for (du, dv) in [(0, 0), (w, 0), (w, h), (0, h)] {
                            let mut p = [0.0f32; 3];
                            p[axis] = plane as f32;
                            p[u] = (a + du) as f32;
                            p[v] = (b + dv) as f32;
                            verts.push(Vector::new(p[0], p[1], p[2]));
                        }
                        // Counter-clockwise from outside, as VOXEL winds them.
                        if sign > 0 {
                            tris.push([base, base + 1, base + 2]);
                            tris.push([base, base + 2, base + 3]);
                        } else {
                            tris.push([base, base + 2, base + 1]);
                            tris.push([base, base + 3, base + 2]);
                        }
                    }
                }
            }
        }
    }
    (!tris.is_empty()).then_some((verts, tris))
}

fn edge_flags() -> TriMeshFlags {
    TriMeshFlags::FIX_INTERNAL_EDGES | TriMeshFlags::MERGE_DUPLICATE_VERTICES
}

fn trimesh_collider(cells: &Cells, s: [i32; 3], group: u8, flags: bool) -> Option<Collider> {
    let (v, t) = section_trimesh(cells, s, group)?;
    let b = if flags {
        ColliderBuilder::trimesh_with_flags(v, t, edge_flags())
    } else {
        ColliderBuilder::trimesh(v, t)
    };
    let origin = s.map(|v| (v * SECTION) as f32);
    Some(
        b.expect("valid trimesh")
            .translation(Vector::new(origin[0], origin[1], origin[2]))
            .build(),
    )
}

fn ivec(c: [i32; 3]) -> IVector {
    IVector::new(c[0], c[1], c[2])
}

fn section_voxels(cells: &Cells, s: [i32; 3]) -> Voxels {
    let origin = s.map(|v| v * SECTION);
    let keys: Vec<_> = cells
        .in_section(s)
        .into_iter()
        .map(|c| ivec([c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]]))
        .collect();
    Voxels::new(Vector::ONE, &keys)
}

/// The floor as colliders for one arm, keyed by section (and group for trimeshes).
struct Floor {
    w: PhysicsWorld,
    arm: Arm,
    cells: Cells,
    handles: BTreeMap<([i32; 3], u8), ColliderHandle>,
}

impl Floor {
    fn new(arm: Arm) -> Self {
        let cells = Cells::floor();
        let mut w = world3();
        let mut handles = BTreeMap::new();
        match arm {
            Arm::Today | Arm::Flags => {
                for s in cells.sections() {
                    for g in 0..2 {
                        if let Some(c) = trimesh_collider(&cells, s, g, arm == Arm::Flags) {
                            handles.insert((s, g), w.colliders.insert(c));
                        }
                    }
                }
            }
            Arm::Sections => {
                let sections = cells.sections();
                let mut shapes: Vec<Voxels> = sections
                    .iter()
                    .map(|&s| section_voxels(&cells, s))
                    .collect();
                for i in 0..shapes.len() {
                    for j in i + 1..shapes.len() {
                        let d: [i32; 3] = std::array::from_fn(|k| sections[j][k] - sections[i][k]);
                        if d.iter().map(|v| v.abs()).sum::<i32>() != 1 {
                            continue;
                        }
                        let (a, b) = shapes.split_at_mut(j);
                        a[i].combine_voxel_states(&mut b[0], ivec(d.map(|v| v * SECTION)));
                    }
                }
                for (s, shape) in sections.into_iter().zip(shapes) {
                    let o = s.map(|v| (v * SECTION) as f32);
                    let c = ColliderBuilder::new(SharedShape::new(shape))
                        .translation(Vector::new(o[0], o[1], o[2]));
                    handles.insert((s, 0), w.colliders.insert(c));
                }
            }
            Arm::Slab => {
                let c = ColliderBuilder::cuboid(SIDE as f32 / 2.0, 0.5, SIDE as f32 / 2.0)
                    .translation(Vector::new(SIDE as f32 / 2.0, 0.5, SIDE as f32 / 2.0));
                handles.insert(([0, 0, 0], 0), w.colliders.insert(c));
            }
            Arm::Whole => {
                let mut keys: Vec<_> = cells.solid.iter().copied().map(ivec).collect();
                keys.sort_by_key(|k| (k.x, k.y, k.z));
                let c = ColliderBuilder::voxels(Vector::ONE, &keys);
                handles.insert(([0, 0, 0], 0), w.colliders.insert(c));
            }
        }
        sync(&mut w);
        Self {
            w,
            arm,
            cells,
            handles,
        }
    }

    fn colliders(&self) -> usize {
        self.handles.len()
    }

    /// Clears one cell the way each arm would: a trimesh arm rebuilds the
    /// section's mesh for that group, a voxel arm flips one voxel and tells the
    /// neighbouring section when the cell sits on a section face. Returns the
    /// time the collider update took.
    fn clear(&mut self, c: [i32; 3]) -> f64 {
        self.cells.solid.remove(&c);
        let s = c.map(|v| v.div_euclid(SECTION));
        // VOXEL remeshes the section anyway, so only the collider build is timed.
        let meshes: Vec<_> = (0..2).map(|g| section_trimesh(&self.cells, s, g)).collect();
        let start = Instant::now();
        match self.arm {
            Arm::Slab => {}
            Arm::Today | Arm::Flags => {
                // The cell and its exposed neighbours may sit in either group.
                for (g, mesh) in meshes.into_iter().enumerate() {
                    let (Some(h), Some((v, t))) = (self.handles.get(&(s, g as u8)), mesh) else {
                        continue;
                    };
                    let shape = if self.arm == Arm::Flags {
                        SharedShape::trimesh_with_flags(v, t, edge_flags())
                    } else {
                        SharedShape::trimesh(v, t)
                    };
                    self.w.colliders[*h].set_shape(shape.expect("valid trimesh"));
                }
            }
            Arm::Sections => {
                let h = self.handles[&(s, 0)];
                let origin = s.map(|v| v * SECTION);
                let local = ivec([c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]]);
                let shape = self.w.colliders[h].shape_mut().as_voxels_mut().unwrap();
                shape.set_voxel(local, false);
                // On a section face, the neighbour learns about it too.
                for axis in 0..3 {
                    for sign in [-1, 1] {
                        let lv = [local.x, local.y, local.z][axis];
                        if !(lv == 0 && sign < 0 || lv == SECTION - 1 && sign > 0) {
                            continue;
                        }
                        let mut ns = s;
                        ns[axis] += sign;
                        if let Some(&nh) = self.handles.get(&(ns, 0)) {
                            let shift: [i32; 3] = std::array::from_fn(|k| (ns[k] - s[k]) * SECTION);
                            let mut other =
                                self.w.colliders[nh].shape().as_voxels().unwrap().clone();
                            let mine = self.w.colliders[h].shape_mut().as_voxels_mut().unwrap();
                            mine.propagate_voxel_change(&mut other, local, ivec(shift));
                            self.w.colliders[nh].set_shape(SharedShape::new(other));
                        }
                    }
                }
            }
            Arm::Whole => {
                let h = self.handles[&([0, 0, 0], 0)];
                let shape = self.w.colliders[h].shape_mut().as_voxels_mut().unwrap();
                shape.set_voxel(ivec(c), false);
            }
        }
        start.elapsed().as_secs_f64() * 1e3
    }
}

/// Blockloom mirrors Unity's CharacterController defaults: skin 0.08, step 0.3,
/// slope 45, autostep min width half the radius, no sliding, no snapping.
fn controller(radius: f32) -> KinematicCharacterController {
    KinematicCharacterController {
        up: Vector::Y,
        offset: CharacterLength::Absolute(0.08),
        slide: true,
        autostep: Some(CharacterAutostep {
            max_height: CharacterLength::Absolute(0.3),
            min_width: CharacterLength::Absolute(radius * 0.5),
            include_dynamic_bodies: true,
        }),
        max_slope_climb_angle: 45f32.to_radians(),
        min_slope_slide_angle: std::f32::consts::FRAC_PI_2,
        snap_to_ground: None,
        normal_nudge_factor: 1.0e-4,
    }
}

const RADIUS: f32 = 0.5;
const HEIGHT: f32 = 2.0;

fn capsule() -> SharedShape {
    SharedShape::capsule_y(HEIGHT / 2.0 - RADIUS, RADIUS)
}

/// A horizontal component over 0.1 in a contact normal on flat ground: a ghost.
fn ghost(n: Vector) -> bool {
    let n = n.normalize_or_zero();
    (n.x * n.x + n.z * n.z).sqrt() > 0.1
}

#[derive(Default, Debug)]
struct Walk {
    ghosts: usize,
    y_spread: f32,
    shortfall: f32,
    grounded_ticks: usize,
    /// Ticks that moved less than half the asked distance, and where the first was.
    stalls: usize,
    first_stall: Option<(f32, f32)>,
    first_ghost: Option<(f32, f32)>,
    ghost_normal: Option<[f32; 3]>,
    /// Stalls by the x cell they happened in.
    stall_cells: BTreeMap<i32, usize>,
}

/// A character walks the diagonal across both section seams on each axis and
/// the glowing row, with a small downward push every tick to stay on the floor.
fn walk(floor: &Floor, speed: f32) -> Walk {
    let ctl = controller(RADIUS);
    let shape = capsule();
    // Off the exact diagonal, which would run along the internal edge of every
    // merged quad's two triangles.
    let start = Vector::new(3.0, 1.0 + HEIGHT / 2.0 + 0.08, 6.0);
    let dir = Vector::new(1.0, 0.0, 0.9).normalize();
    let length = 88.0 * Vector::new(1.0, 0.0, 0.9).length();
    let ticks = (length / (speed * DT)) as usize;
    // Settle onto the floor first so the spread measures bumps, not the landing.
    let mut pos = Pose::from_translation(start);
    for _ in 0..30 {
        let r = ctl.move_shape(
            DT,
            &floor.w.query_pipeline(),
            shape.as_ref(),
            &pos,
            -Vector::Y * 0.02,
            |_| {},
        );
        pos.translation += r.translation;
    }
    let start = pos.translation;
    let mut out = Walk::default();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let q = floor.w.query_pipeline();
    for _ in 0..ticks {
        let d = dir * speed * DT - Vector::Y * 0.02;
        let here = (pos.translation.x, pos.translation.z);
        let mut ghosts = 0;
        let mut normal = None;
        let r = ctl.move_shape(DT, &q, shape.as_ref(), &pos, d, |hit| {
            if ghost(hit.hit.normal1) {
                ghosts += 1;
                normal.get_or_insert(hit.hit.normal1);
            }
        });
        if let (None, Some(n)) = (out.ghost_normal, normal) {
            out.ghost_normal = Some([n.x, n.y, n.z].map(|v| (v * 1000.0).round() / 1000.0));
        }
        if ghosts > 0 {
            out.ghosts += ghosts;
            out.first_ghost.get_or_insert(here);
        }
        if r.translation.dot(dir) < 0.5 * speed * DT {
            out.stalls += 1;
            out.first_stall.get_or_insert(here);
            *out.stall_cells.entry(here.0.floor() as i32).or_default() += 1;
        }
        pos.translation += r.translation;
        if r.grounded {
            out.grounded_ticks += 1;
        }
        lo = lo.min(pos.translation.y);
        hi = hi.max(pos.translation.y);
    }
    out.y_spread = hi - lo;
    let travelled = (pos.translation - start).dot(dir);
    out.shortfall = ticks as f32 * speed * DT - travelled;
    out
}

#[derive(Default, Debug)]
struct Slide {
    ghost_ticks: usize,
    max_tilt_deg: f32,
    y_spread: f32,
    heading_deg: f32,
    distance: f32,
    /// Where the body rose highest above its starting height.
    bump_z: f32,
}

/// A dynamic body launched along +z at `x`, crossing the section seam at z = 32,
/// the glowing row and (for the ball) the seam at z = 64.
fn slide(floor: &mut Floor, ball: bool, x: f32, z: f32, speed: f32, ticks: usize) -> Slide {
    let w = &mut floor.w;
    let half = 0.4;
    let collider = if ball {
        ColliderBuilder::ball(half).friction(0.5)
    } else {
        // Low friction so a 3 m/s push carries it about 20 m, over two seams.
        ColliderBuilder::cuboid(half, half, half)
            .friction(0.02)
            .friction_combine_rule(CoefficientCombineRule::Min)
    };
    let start = Vector::new(x, 1.0 + half + 0.001, z);
    let mut body = RigidBodyBuilder::dynamic()
        .translation(start)
        .linvel(Vector::new(0.0, 0.0, speed));
    if ball {
        body = body.angvel(Vector::new(speed / half, 0.0, 0.0));
    }
    let (bh, ch) = w.insert(body, collider);
    let mut out = Slide::default();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for _ in 0..ticks {
        w.step();
        let b = &w.bodies[bh];
        let t = b.translation();
        lo = lo.min(t.y);
        if t.y > hi {
            hi = t.y;
            out.bump_z = t.z;
        }
        if !ball {
            let up = b.rotation() * Vector::Y;
            out.max_tilt_deg = out
                .max_tilt_deg
                .max(up.y.clamp(-1.0, 1.0).acos().to_degrees());
        }
        let mut g = false;
        for pair in w.contact_pairs_with(ch) {
            for m in pair.manifolds() {
                if !m.data.solver_contacts.is_empty() && ghost(m.data.normal) {
                    g = true;
                }
            }
        }
        out.ghost_ticks += usize::from(g);
    }
    let t = w.bodies[bh].translation();
    out.y_spread = hi - lo;
    out.heading_deg = (t.x - start.x).atan2(t.z - start.z).to_degrees();
    out.distance = t.z - start.z;
    w.remove_body(bh);
    out
}

/// Ticks after the edit until a crate resting on the removable cell starts to
/// fall, and how long the collider update took. The crate fits inside the cell.
fn dig(floor: &mut Floor) -> (Option<usize>, f64) {
    let half = 0.3;
    let at = Vector::new(HOLE[0] as f32 + 0.5, 1.0 + half, HOLE[2] as f32 + 0.5);
    let (bh, _) = floor.w.insert(
        RigidBodyBuilder::dynamic().translation(at),
        ColliderBuilder::cuboid(half, half, half),
    );
    run(&mut floor.w, 120);
    let rest = floor.w.bodies[bh].translation().y;
    let ms = floor.clear(HOLE);
    floor.w.bodies[bh].wake_up(true);
    let mut fell = None;
    for t in 0..60 {
        floor.w.step();
        if floor.w.bodies[bh].translation().y < rest - 0.01 {
            fell = Some(t);
            break;
        }
    }
    floor.w.remove_body(bh);
    (fell, ms)
}

/// The controller gate, run first: Rapier's overlap recovery calls the query
/// dispatcher's `contact`, which has no `Voxels` arm in parry 0.31.1, and the
/// controller skips the resulting error without a word. A capsule started 5 cm
/// into a voxel floor therefore stays there, where a trimesh floor pushes it out.
#[test]
fn overlap_recovery_against_a_voxel_floor() {
    let shape = capsule();
    let sunk = Vector::new(10.5, 1.0 + HEIGHT / 2.0 - 0.05, 10.5);
    let mut results = Vec::new();
    for arm in ARMS {
        let floor = Floor::new(arm);
        let q = floor.w.query_pipeline();
        let ctl = controller(RADIUS);
        let mut pos = Pose::from_translation(sunk);
        for _ in 0..4 {
            let r = ctl.move_shape(DT, &q, shape.as_ref(), &pos, Vector::ZERO, |_| {});
            pos.translation += r.translation;
        }
        let rise = pos.translation.y - sunk.y;
        println!("{arm:?}: a capsule 5 cm into the floor rises {rise:.4} m in four zero moves");
        results.push((arm, rise));
    }
    let voxels = Voxels::new(Vector::ONE, &[IVector::ZERO]);
    let contact = DefaultQueryDispatcher.contact(
        &Pose::from_translation(Vector::new(0.5, 1.9, 0.5)),
        shape.as_ref(),
        &voxels,
        0.0,
    );
    println!(
        "dispatcher contact(capsule, voxels): {:?}",
        contact.map(|c| c.is_some())
    );
    assert!(
        contact.is_err(),
        "parry 0.31.1 has no contact query against voxels"
    );
    for (arm, rise) in results {
        match arm {
            Arm::Slab | Arm::Today | Arm::Flags => {
                assert!(rise > 0.04, "{arm:?}: a trimesh floor recovers")
            }
            Arm::Sections | Arm::Whole => {
                assert!(
                    rise.abs() < 1e-4,
                    "{arm:?}: recovery is skipped against voxels"
                )
            }
        }
    }
}

/// The main comparison: ghost contacts and bumps for a walking and sprinting
/// character, a sliding crate and a rolling ball, plus the dig-to-fall delay
/// and the per-edit collider update cost.
#[test]
fn voxel_floor_seams() {
    // A Rapier debug assertion can fire inside a step; record it as a result
    // rather than losing the other arms.
    fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|e| {
            e.downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .to_string()
        })
    }
    std::panic::set_hook(Box::new(|_| {}));
    let mut rows = Vec::new();
    for arm in [Arm::Slab, Arm::Today, Arm::Flags, Arm::Sections, Arm::Whole] {
        let floor = Floor::new(arm);
        let colliders = floor.colliders();
        let walk2 = walk(&floor, 2.0);
        let sprint = walk(&floor, 8.0);
        let crate_ = guarded(|| slide(&mut Floor::new(arm), false, 40.5, 26.0, 3.0, 600));
        let ball = guarded(|| slide(&mut Floor::new(arm), true, 10.5, 26.0, 5.0, 600));
        let dug = guarded(|| dig(&mut Floor::new(arm)));
        println!(
            "{arm:?} ({colliders} colliders):\n  walk {walk2:?}\n  sprint {sprint:?}\n  \
             crate {crate_:?}\n  ball {ball:?}\n  dig (fall tick, update ms) {dug:?}"
        );
        rows.push((arm, walk2, sprint, crate_, ball, dug));
    }
    let _ = std::panic::take_hook();
    let row = |a: Arm| rows.iter().find(|r| r.0 == a).unwrap();
    let slab = row(Arm::Slab);
    for (arm, walk2, sprint, crate_, ball, dug) in &rows {
        // The character: seams add nothing a perfect plane does not already show.
        // The controller stalls now and then and reports slightly tilted normals
        // on a single cuboid too, so those are its own behaviour, not seams.
        assert!(
            walk2.stalls <= slab.1.stalls * 3 / 2,
            "{arm:?}: walk stalls like a plane"
        );
        assert!(
            sprint.stalls <= slab.2.stalls * 3 / 2,
            "{arm:?}: sprint stalls like a plane"
        );
        assert!(
            walk2.y_spread < 0.05 && sprint.y_spread < 0.06,
            "{arm:?}: no step-sized bump"
        );
        // The crate slides 20 m over a section seam with no ghost contact on any arm.
        let c = crate_.as_ref().expect("the crate runs on every arm");
        assert_eq!(
            c.ghost_ticks, 0,
            "{arm:?}: no ghost contact under the crate"
        );
        assert!(
            c.max_tilt_deg < 1.0 && c.distance > 19.0,
            "{arm:?}: the crate does not trip"
        );
        // Digging: with the collider updated on the edit tick, the crate drops
        // two steps later on every arm (one to see the gap, one to clear 1 cm).
        if *arm != Arm::Slab {
            assert_eq!(
                dug.as_ref().unwrap().0,
                Some(2),
                "{arm:?}: falls right after the edit"
            );
        }
        match arm {
            Arm::Slab | Arm::Flags => {
                let b = ball.as_ref().unwrap();
                assert!(
                    b.heading_deg.abs() < 0.05 && b.y_spread < 0.005,
                    "{arm:?}: a clean roll"
                );
            }
            // Today the ball hops 3 cm and turns half a degree crossing an
            // internal edge; the edge flags remove it.
            Arm::Today => {
                let b = ball.as_ref().unwrap();
                assert!(b.y_spread > 0.01, "today's trimesh bumps the ball");
            }
            // Rapier's ball-against-voxels manifolds trip a solver graph check
            // in debug builds; release builds run on with an unchecked graph.
            Arm::Sections | Arm::Whole if cfg!(debug_assertions) => {
                let e = ball
                    .as_ref()
                    .expect_err("the ball trips Rapier's graph check on voxels");
                assert!(e.contains("solver contact graph"), "{arm:?}: {e}");
            }
            Arm::Sections | Arm::Whole => {}
        }
    }
    // Per edit, Rapier rebuilds a merged section trimesh in a few hundredths of
    // a millisecond, so the collider update is no reason to switch shapes.
    let today = row(Arm::Today).5.as_ref().unwrap().1;
    let sections = row(Arm::Sections).5.as_ref().unwrap().1;
    println!("collider update per edit: trimesh {today:.4} ms, voxels {sections:.4} ms");
    assert!(
        today < 0.5,
        "a section trimesh rebuild stays well under a millisecond"
    );
}

/// Memory per section: a flat 32 by 32 floor and a full 32-cubed block, for a
/// voxel shape against the trimesh VOXEL builds today.
#[test]
fn voxel_section_memory() {
    let flat = Cells::floor();
    let mut full = Cells {
        solid: HashSet::new(),
    };
    for x in 0..SECTION {
        for y in 0..SECTION {
            for z in 0..SECTION {
                full.solid.insert([x, y, z]);
            }
        }
    }
    for (name, cells) in [("flat", &flat), ("solid", &full)] {
        let s = [0, 0, 0];
        let vox = section_voxels(cells, s);
        let tri = trimesh_collider(cells, s, 0, false).unwrap();
        let tri_bytes = tri.shape().as_trimesh().unwrap().heap_memory_size();
        let start = Instant::now();
        let _ = section_voxels(cells, s);
        let vox_ms = start.elapsed().as_secs_f64() * 1e3;
        let (v, t) = section_trimesh(cells, s, 0).unwrap();
        let start = Instant::now();
        let _ = SharedShape::trimesh(v, t);
        let tri_ms = start.elapsed().as_secs_f64() * 1e3;
        println!(
            "{name} section: voxels {} bytes built in {vox_ms:.3} ms, trimesh {tri_bytes} bytes \
             built in {tri_ms:.3} ms",
            vox.heap_memory_size()
        );
        assert!(
            vox.heap_memory_size() <= 64 * 1024,
            "{name}: a section fits in 64 KiB"
        );
    }
}

/// The floor with things to run into: a two-high wall at x = 40 (crossing both
/// z section seams and the glowing row, so its faces meet in T-junctions), a
/// one-high ledge at x = 20 to 22, and two rows touching along one edge, at
/// x = 60, y = 1 and x = 61, y = 2 for z = 55 to 65: the only shape where four
/// faces share an edge.
fn walled() -> Cells {
    let mut cells = Cells::floor();
    for z in 10..86 {
        for y in 1..=2 {
            cells.solid.insert([40, y, z]);
        }
        for x in 20..=22 {
            cells.solid.insert([x, 1, z]);
        }
    }
    for z in 55..66 {
        cells.solid.extend([[60, 1, z], [61, 2, z]]);
    }
    cells
}

fn walled_world(cells: &Cells, flags: bool) -> PhysicsWorld {
    let mut w = world3();
    for s in cells.sections() {
        for g in 0..2 {
            if let Some(c) = trimesh_collider(cells, s, g, flags) {
                w.colliders.insert(c);
            }
        }
    }
    sync(&mut w);
    w
}

/// The farthest a character gets walking +x at `z` from `x` for two seconds,
/// and the highest it climbs.
fn walk_into(w: &PhysicsWorld, x: f32, z: f32) -> (f32, f32) {
    let ctl = controller(RADIUS);
    let shape = capsule();
    let mut pos = Pose::from_translation(Vector::new(x, 1.0 + HEIGHT / 2.0 + 0.08, z));
    let q = w.query_pipeline();
    let (mut far, mut top) = (f32::MIN, f32::MIN);
    for _ in 0..120 {
        let d = Vector::new(6.0 * DT, -0.02, 0.0);
        let r = ctl.move_shape(DT, &q, shape.as_ref(), &pos, d, |_| {});
        pos.translation += r.translation;
        far = far.max(pos.translation.x);
        top = top.max(pos.translation.y);
    }
    (far, top)
}

/// The farthest a body thrown +x at `z` gets, and where it ends.
fn throw(w: &mut PhysicsWorld, ball: bool, at: Vector, v: Vector) -> (f32, Vector) {
    let half = 0.4;
    let collider = if ball {
        ColliderBuilder::ball(half)
    } else {
        ColliderBuilder::cuboid(half, half, half)
    };
    let (bh, _) = w.insert(
        RigidBodyBuilder::dynamic().translation(at).linvel(v),
        collider,
    );
    let mut far = f32::MIN;
    for _ in 0..240 {
        w.step();
        far = far.max(w.bodies[bh].translation().x);
    }
    let end = w.bodies[bh].translation();
    w.remove_body(bh);
    (far, end)
}

/// The edge flags only smooth edges two coplanar-or-not faces share. Where
/// faces meet in a T-junction the edge belongs to one face, and where four
/// faces share an edge its pseudo-normal sums to zero and Parry skips the
/// correction for that triangle. Neither may let anything through a wall.
#[test]
fn voxel_walls_still_block() {
    let cells = walled();
    let feet = 1.0 + HEIGHT / 2.0;
    for flags in [false, true] {
        let mut w = walled_world(&cells, flags);
        // Into the wall away from and on the glowing row, and at a section seam.
        for z in [40.5, 48.5, 32.0] {
            let (far, top) = walk_into(&w, 34.0, z);
            println!("flags {flags}: walk at z {z}: x {far:.3}, y {top:.3}");
            assert!(
                far < 40.0 - RADIUS + 0.01,
                "flags {flags}: walked into the wall at z {z}"
            );
            assert!(top < feet + 0.2, "flags {flags}: climbed the wall at z {z}");
        }
        // A one-high ledge is over the 0.3 step.
        let (far, top) = walk_into(&w, 14.0, 48.5);
        println!("flags {flags}: ledge: x {far:.3}, y {top:.3}");
        assert!(
            far < 20.0 - RADIUS + 0.01 && top < feet + 0.2,
            "flags {flags}: took the ledge"
        );
        // Thrown hard at the wall, a ball and a crate bounce off it.
        for (ball, z) in [(true, 48.5), (false, 32.0), (true, 63.9)] {
            let at = Vector::new(34.0, 1.45, z);
            let (far, end) = throw(&mut w, ball, at, Vector::new(15.0, 0.0, 0.0));
            println!("flags {flags}: thrown ball {ball} at z {z}: x {far:.3}, end {end:?}");
            assert!(
                far < 40.0 - 0.39,
                "flags {flags}: through the wall at z {z}"
            );
        }
        // Rolled along the four-face edge on top of the lower row, a ball
        // stays on it.
        let at = Vector::new(60.6, 2.41, 56.0);
        let (_, end) = throw(&mut w, true, at, Vector::new(0.0, 0.0, 3.0));
        println!("flags {flags}: ball along the shared edge ends {end:?}");
        assert!(
            (end.y - 2.4).abs() < 0.02 && end.x < 61.0,
            "flags {flags}: left the edge"
        );
    }
}
