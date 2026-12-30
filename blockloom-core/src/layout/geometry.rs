//! Physical evidence for the orthogonal kit. Distances are pixels.

use super::{Ids, Issue, Link, OPENING, SIZE, Spec, WALL};
use crate::components::ActorComponent as Component;
use crate::nav;
use crate::physics::geometry::Solid2;
use crate::physics::motor::{MotorOwner, MoveSpace};
use crate::physics::{ColliderGeometry, PhysicsPlan, PlannedShape, pair_collides};
use crate::project::{Actor, Project};
use crate::scene::{BodyKind, Mode, Visual};
use glam::Vec2;
use std::collections::{BTreeMap, BTreeSet};

mod turns;

const HALF: f32 = SIZE * 0.5;
const SIDES: [[i32; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];
const SIDE_NAMES: [&str; 4] = ["west", "east", "south", "north"];
type Centers<'a> = BTreeMap<&'a str, Vec2>;
type Grid<'a> = BTreeMap<[i32; 2], (&'a str, [bool; 4])>;

fn at(actor: &Actor) -> Vec2 {
    let [x, y, _] = actor.placement().position;
    Vec2::new(x, y)
}

#[derive(Clone, Copy)]
struct Rect {
    lo: Vec2,
    hi: Vec2,
}

impl Rect {
    fn solid(actor: &Actor) -> Result<Self, Issue> {
        let physics = actor.physics();
        if physics.body != BodyKind::Static
            || physics.trigger
            || physics.one_way
            || physics.character_controller
            || physics.collision_layer != 1
            || !physics.sees_layer(1)
            || !physics.gravity_scale.is_finite()
            || !physics.friction.is_finite()
            || !physics.restitution.is_finite()
            || !physics.density.is_finite()
            || physics.mass.is_some_and(|mass| !mass.is_finite())
        {
            return Err(Issue::unknown(
                &actor.name,
                "Unsupported wall physics: use a solid static body on layer 1 that sees the player",
            ));
        }
        let Some(Visual::Rect { size, .. }) = actor.visual() else {
            return Err(Issue::unknown(
                &actor.name,
                "Unknown obstacle: use a rectangle",
            ));
        };
        let half = Vec2::from(*size) * 0.5;
        let lo = at(actor) - half;
        let hi = at(actor) + half;
        if !lo.cmplt(hi).all()
            || !hi.is_finite()
            || !lo.is_finite()
            || lo != lo.round()
            || hi != hi.round()
            || hi - lo != Vec2::from(*size)
            || (lo + hi) * 0.5 != at(actor)
            || lo.abs().max(hi.abs()).max_element() > 64.0 * SIZE
        {
            return Err(Issue::unknown(
                &actor.name,
                "Unsupported obstacle bounds: use positive sizes with edges on whole pixels near the rooms",
            ));
        }
        Ok(Self { lo, hi })
    }

    // Exact distance to a horizontal or vertical segment, including its ends.
    fn touches(self, a: Vec2, b: Vec2, radius: f32) -> bool {
        let gap = (self.lo - a.max(b)).max(a.min(b) - self.hi).max(Vec2::ZERO);
        gap.length_squared() <= radius * radius
    }
}

fn check_actor(actor: &Actor, role: &str) -> Result<(), Issue> {
    let interactive = role == "player"
        || role == "bell"
        || role.starts_with("pickup/")
        || role.starts_with("gate/");
    let floor = role.starts_with("room/") && role.ends_with("/floor");
    let physical = interactive || floor || actor.physics().body != BodyKind::None;
    if !interactive && !actor.graph.strands.is_empty() {
        return Err(Issue::unknown(
            &actor.name,
            "Custom behavior could change the route: check this layout without extra blocks",
        ));
    }
    for part in actor.components.iter() {
        match part {
            Component::Place { .. }
            | Component::Look { .. }
            | Component::Render { .. }
            | Component::Prefab { .. }
            | Component::Body { .. } => {}
            Component::Room { room }
                if floor
                    && !room.camera
                    && !room.stream
                    && room.size == [SIZE; 2]
                    && room.doorway.to.is_empty()
                    && room.doorway_3d.to.is_empty() => {}
            Component::Parent { .. } if !physical => {}
            Component::CharacterController { .. }
            | Component::CharacterMotor { .. }
            | Component::PlayerCamera { .. }
            | Component::Camera { .. }
                if role == "player" => {}
            Component::Collider { .. } if role == "bell" || role.starts_with("pickup/") => {}
            _ => {
                return Err(Issue::unknown(
                    &actor.name,
                    format!(
                        "{} is outside the static kit: use plain scenery or check this change manually",
                        part.name()
                    ),
                ));
            }
        }
    }
    let placement = actor.placement();
    let positive = |v: &f32| v.is_finite() && *v > 0.;
    let shape_ok = match actor.visual() {
        Some(Visual::Rect { size, .. }) => size.iter().all(positive),
        Some(Visual::Circle { radius, .. }) => positive(radius),
        None => !physical,
        _ => false,
    };
    if !placement
        .position
        .iter()
        .chain(&placement.rotation)
        .all(|x| x.is_finite())
        || !placement.scale3().iter().all(|s| s.is_finite() && *s != 0.)
        || actor.components.count("Place") != 1
        || actor.components.count("Look") > 1
        || actor.components.count("Body") > 1
        || !shape_ok
        || physical
            && (placement.rotation != [0.0; 3]
                || placement.scale != 1.0
                || placement.stretch != [1.0; 3])
    {
        return Err(Issue::unknown(
            &actor.name,
            "Unsupported geometry: use one unrotated, unscaled shape with a finite position",
        ));
    }
    Ok(())
}

fn clearance(project: &Project, plan: &PhysicsPlan, player: &Actor) -> Result<f32, Issue> {
    let ([controller], [motor]) = (&plan.controllers[..], &plan.motors[..]) else {
        return Err(Issue::invalid(
            "player",
            "Missing player: keep one controller and motor",
        ));
    };
    let c = &controller.spec;
    let m = &motor.spec;
    if controller.actor != player.id
        || motor.actor != player.id
        || !c.enabled
        || !c.detect_collisions
        || !c.overlap_recovery
        || c.center != [0.0; 3]
        || c.layer != 1
        || c.layer_overrides != Default::default()
        || c.up != [0.0, 1.0, 0.0]
        || c.step_offset != 0.0
        || c.slope_limit != 45.0
        || c.radius != 16.0
        || c.height != c.radius * 2.0
        || c.skin_width != 2.0
        || !(0.0..=0.05).contains(&c.min_move_distance)
        || !m.enabled
        || !m.top_down
        || m.owner != MotorOwner::Player
        || m.player != 0
        || m.space != MoveSpace::World
        || !m.normalize_input
        || m.crouch_height != 0.0
        || m.max_jumps != 0
        || m.walk_speed != 240.0
        || m.sprint_speed != 384.0
        || m.ground_acceleration != 2400.0
        || m.ground_braking != 2880.0
        || project.world.fixed_rate != 60.0
        || project.world.gravity != [0.0; 3]
    {
        return Err(Issue::unknown(
            "player",
            "Movement has changed: restore the top-down player, 32 px round controller, no steps and zero gravity at 60 Hz",
        ));
    }
    let nav = &project.world.navigation;
    let radius = c.radius + c.skin_width;
    if nav.agent_radius != super::WALKER_RADIUS || !nav.links.is_empty() || !nav.areas.is_empty() {
        return Err(Issue::unknown(
            "navigation",
            "Corners need clearance beyond the controller skin: set the walker radius to 20 px and remove extra links and areas",
        ));
    }
    // Reserve a full sprint tick, braking distance and a pixel beyond the skin.
    let speed = m.sprint_speed;
    Ok(radius + speed / project.world.fixed_rate + speed * speed / (2.0 * m.ground_braking) + 1.0)
}

fn check_trigger(
    project: &Project,
    plan: &PhysicsPlan,
    actor: &Actor,
    center: Vec2,
    shape: Solid2,
) -> Result<(), Issue> {
    let controller = &plan.controllers[0];
    let valid = actor.components.count("Collider") == 1
        && actor
            .components
            .colliders()
            .all(|c| matches!(c.geometry, ColliderGeometry::FromLook))
        && plan.colliders.iter().any(|c| {
            c.actor == actor.id
                && c.enabled
                && c.trigger
                && !c.one_way
                && c.filter == controller.filter
                && c.contact_offset.is_none()
                && c.position == [0.0; 3]
                && c.rotation == [0.0, 0.0, 0.0, 1.0]
                && matches!(&c.shape, PlannedShape::Two(actual) if *actual == shape)
                && pair_collides(
                    &controller.filter,
                    &c.filter,
                    &project.physics.layers,
                    Mode::TwoD,
                )
        });
    if at(actor) != center || !valid {
        return Err(Issue::invalid(
            &actor.name,
            "Interaction cannot be confirmed: restore the centered trigger and its collision with the player",
        ));
    }
    Ok(())
}

// A side is either solid or has one centered opening. Require complete coverage
// across the wall thickness, including the four corners.
fn ports(id: &str, center: Vec2, walls: &[(&str, Rect)]) -> Result<[bool; 4], Issue> {
    let prefix = format!("room/{id}/");
    let mut sides: [Vec<(f32, f32)>; 4] = Default::default();
    for &(name, rect) in walls {
        if !name.starts_with(&prefix) {
            continue;
        }
        let lo = rect.lo - center;
        let hi = rect.hi - center;
        let Some(side) = (0..4usize).find(|&i| {
            let axis = i / 2;
            hi[axis] - lo[axis] == WALL
                && if i % 2 == 0 {
                    lo[axis] == -HALF
                } else {
                    hi[axis] == HALF
                }
        }) else {
            return Err(Issue::invalid(
                name,
                "Wall is off its edge: align it inside the room at full thickness",
            ));
        };
        let along = 1 - side / 2;
        sides[side].push((lo[along], hi[along]));
    }
    let mut openings = [false; 4];
    for (i, spans) in sides.iter_mut().enumerate() {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        // North and south own the corners. No overlap or gap is allowed.
        let extent = if i < 2 { HALF - WALL } else { HALF };
        if spans.as_slice() == [(-extent, extent)] {
            continue;
        }
        if spans.as_slice() != [(-extent, -OPENING / 2.0), (OPENING / 2.0, extent)] {
            return Err(Issue::invalid(
                id,
                format!(
                    "Broken {} wall: seal the whole side or center one {OPENING} px opening",
                    SIDE_NAMES[i]
                ),
            ));
        }
        openings[i] = true;
    }
    Ok(openings)
}

fn check_navigation(
    project: &Project,
    links: &[Link],
    centers: &Centers<'_>,
    open: bool,
    solids: &BTreeMap<String, [i32; 4]>,
) -> Result<usize, Issue> {
    let mut mesh =
        nav::build_mesh(project).map_err(|message| Issue::unknown("navigation", message))?;
    mesh.set_search_delta(0.).set_search_steps(1);
    for link in links {
        let a = centers[link.a.as_str()];
        let b = centers[link.b.as_str()];
        if link.gate && !open {
            if mesh.point_in_mesh((a + b) * 0.5) {
                return Err(Issue::unknown(
                    &link.a,
                    format!(
                        "The closed gate to {} appears walkable: check the navigation mesh",
                        link.b
                    ),
                ));
            }
            continue;
        }
        for (from, to) in [(a, b), (b, a)] {
            // Check endpoints before find_route can project them onto the mesh.
            if !nav::contains_point(&mesh, from.into())
                || !nav::contains_point(&mesh, to.into())
                || !nav::find_route(&mesh, from.into(), to.into(), &project.world.navigation, 1)
                    .is_some_and(|path| {
                        path.iter().all(|p| {
                            let point = Vec2::from(*p);
                            point.cmpge(a.min(b)).all() && point.cmple(a.max(b)).all()
                        }) && path.last() == Some(&to.to_array())
                    })
            {
                return Err(Issue::unknown(
                    &link.a,
                    format!(
                        "Navigation cannot confirm the direct path to {}: clear the lane between room centers",
                        link.b
                    ),
                ));
            }
        }
    }
    turns::check(
        &mesh,
        &project.world.navigation,
        links,
        centers,
        open,
        solids,
    )
}

#[derive(Default)]
struct SceneEvidence<'a> {
    actors: BTreeMap<&'a str, &'a Actor>,
    walls: Vec<(&'a str, Rect)>,
    gates: BTreeMap<&'a str, Rect>,
}

impl<'a> SceneEvidence<'a> {
    fn read(project: &'a Project, ids: &'a Ids, spec: &Spec) -> Result<Self, Issue> {
        let roles: BTreeMap<_, _> = ids.iter().map(|(k, v)| (v.as_str(), k.as_str())).collect();
        let mut seen = BTreeSet::new();
        let mut evidence = Self::default();
        for actor in &project.actors {
            if !seen.insert(actor.id.as_str()) || actor.id.is_empty() || roles.len() != ids.len() {
                return Err(Issue::invalid(
                    "actors",
                    "Ambiguous identity: restore unique actor IDs",
                ));
            }
            let role = roles.get(actor.id.as_str()).copied().unwrap_or("");
            if !role.is_empty() {
                evidence.actors.insert(role, actor);
            }
            check_actor(actor, role)?;
            if actor.physics().body != BodyKind::None {
                let rect = Rect::solid(actor)?;
                if role.starts_with("gate/") {
                    evidence.gates.insert(role, rect);
                } else if role
                    .strip_prefix("room/")
                    .and_then(|rest| rest.split_once('/'))
                    .is_some_and(|(slot, _)| spec.rooms.iter().any(|room| room.id == slot))
                {
                    evidence.walls.push((role, rect));
                } else {
                    return Err(Issue::unknown(
                        &actor.name,
                        "Extra obstacle could block a route: remove its body or check this layout manually",
                    ));
                }
            }
        }
        Ok(evidence)
    }

    fn member(&self, role: &str) -> Result<&'a Actor, Issue> {
        self.actors
            .get(role)
            .copied()
            .ok_or_else(|| Issue::invalid(role, "Missing layout actor: restore the linked member"))
    }

    // The progression check permits entering and leaving without collecting.
    // A square around the flower must join all four approach lanes.
    fn can_skip(&self, center: Vec2, radius: f32, margin: f32) -> bool {
        let offset = SIZE * 0.25;
        let corners = [
            Vec2::new(-offset, -offset),
            Vec2::new(offset, -offset),
            Vec2::new(offset, offset),
            Vec2::new(-offset, offset),
        ];
        let mut solids = self
            .walls
            .iter()
            .map(|(_, rect)| rect)
            .chain(self.gates.values());
        offset > radius + margin
            && solids.all(|rect| {
                corners
                    .iter()
                    .enumerate()
                    .all(|(i, &a)| !rect.touches(center + a, center + corners[(i + 1) % 4], margin))
            })
    }
}

fn rooms<'a>(spec: &'a Spec, scene: &SceneEvidence<'_>) -> Result<(Centers<'a>, Grid<'a>), Issue> {
    let mut centers = BTreeMap::new();
    let mut grid = BTreeMap::new();
    for room in &spec.rooms {
        let id = room.id.as_str();
        let floor = scene.member(&format!("room/{id}/floor"))?;
        let center = at(floor);
        if room.cell.iter().any(|v| v.unsigned_abs() > 32)
            || center != Vec2::from(room.cell.map(|v| v as f32)) * SIZE
            || !matches!(floor.visual(), Some(Visual::Rect { size, .. }) if *size == [SIZE; 2])
            || floor.components.count("Room") != 1
            || floor.physics().body != BodyKind::None
        {
            return Err(Issue::invalid(
                id,
                "Room moved or resized: align its floor and Room with its assigned cell",
            ));
        }
        if centers.insert(id, center).is_some()
            || grid
                .insert(room.cell, (id, ports(id, center, &scene.walls)?))
                .is_some()
        {
            return Err(Issue::invalid(
                id,
                "Rooms overlap or repeat: give each room its own ID and cell",
            ));
        }
    }
    Ok((centers, grid))
}

// Matching all four walls closes the upper bound on movement. Paired center
// sweeps give the lower bound. Stop if either is missing.
fn crossings(
    centers: &Centers<'_>,
    grid: &Grid<'_>,
    scene: &mut SceneEvidence<'_>,
    margin: f32,
) -> Result<Vec<Link>, Issue> {
    let mut links = Vec::new();
    for (&cell, &(a, openings)) in grid {
        for (i, [dx, dy]) in SIDES.into_iter().enumerate() {
            if !openings[i] {
                continue;
            }
            let neighbor = [cell[0] + dx, cell[1] + dy];
            let Some(&(b, _)) = grid.get(&neighbor).filter(|(_, other)| other[i ^ 1]) else {
                return Err(Issue::invalid(
                    a,
                    format!(
                        "Unpaired {} opening: add a facing port or close the wall",
                        SIDE_NAMES[i]
                    ),
                ));
            };
            if a > b {
                continue;
            }
            let start = centers[a];
            let end = centers[b];
            if let Some((blocker, _)) = scene
                .walls
                .iter()
                .find(|(_, rect)| rect.touches(start, end, margin))
            {
                return Err(Issue::unknown(
                    format!("{a} to {b}"),
                    format!("No clear center lane: move {blocker} away from the player path"),
                ));
            }
            let gate = scene.gates.remove(format!("gate/{a}/{b}").as_str());
            if let Some(rect) = gate {
                let seam = (start + end) * 0.5;
                let half = if dx == 0 {
                    Vec2::new(OPENING * 0.5, WALL)
                } else {
                    Vec2::new(WALL, OPENING * 0.5)
                };
                if rect.lo != seam - half || rect.hi != seam + half {
                    return Err(Issue::invalid(
                        format!("{a} to {b}"),
                        "Gate leaves a gap or is out of place: seal the full opening at the seam",
                    ));
                }
            }
            links.push(Link {
                a: a.into(),
                b: b.into(),
                gate: gate.is_some(),
            });
        }
    }
    if let Some((key, _)) = scene.gates.first_key_value() {
        return Err(Issue::invalid(
            key,
            "Gate has no matching opening: align both ports",
        ));
    }
    links.sort();
    Ok(links)
}

#[cfg(test)]
fn inspect(spec: &Spec, project: &Project, ids: &Ids) -> Result<Vec<Link>, Issue> {
    measure(spec, project, ids).map(|e| e.links)
}

pub(super) fn measure(
    spec: &Spec,
    project: &Project,
    ids: &Ids,
) -> Result<super::Traversal, Issue> {
    if project.scenes.is_empty() || project.world.mode != Mode::TwoD {
        return Err(Issue::unknown(
            "world",
            "Unsupported scene: use a top-down 2D layout",
        ));
    }
    let mut scene = SceneEvidence::read(project, ids, spec)?;
    project
        .physics
        .check_version()
        .map_err(|message| Issue::unknown("physics", message))?;
    let plan = project.physics_plan(&project.physics);
    if let Some(error) = plan.errors().next() {
        return Err(Issue::invalid(
            "physics",
            format!("{}: repair the scene physics", error.message),
        ));
    }
    let player = scene.member("player")?;
    let margin = clearance(project, &plan, player)?;
    if plan.colliders.len() != spec.pickups.len() + 1 {
        return Err(Issue::unknown(
            "triggers",
            "Unexpected collision shapes: keep one trigger per flower and one on the bell",
        ));
    }
    let (centers, grid) = rooms(spec, &scene)?;
    let center = |id: &str| {
        centers
            .get(id)
            .copied()
            .ok_or_else(|| Issue::invalid(id, "Missing room: use an existing slot"))
    };
    if at(player) != center(&spec.start)? {
        return Err(Issue::invalid(
            "player",
            "Wrong spawn: center the player in the entry room",
        ));
    }
    for id in &spec.pickups {
        let at = center(id)?;
        let radius = 12.;
        check_trigger(
            project,
            &plan,
            scene.member(&format!("pickup/{id}"))?,
            at,
            Solid2::Ball { radius },
        )?;
        if !scene.can_skip(at, radius, margin) {
            return Err(Issue::unknown(
                id,
                "Cannot confirm a route around the flower: clear the space between the flower and the walls",
            ));
        }
    }
    check_trigger(
        project,
        &plan,
        scene.member("bell")?,
        center(&spec.exit)?,
        Solid2::Cuboid { half: [16.0; 2] },
    )?;

    // Only integral, bounded rectangles accepted by Rect::solid reach the review.
    let solids = scene
        .walls
        .iter()
        .map(|(key, rect)| (*key, rect))
        .chain(scene.gates.iter().map(|(key, rect)| (*key, rect)))
        .map(|(key, r)| {
            (
                key.to_owned(),
                [r.lo.x as i32, r.lo.y as i32, r.hi.x as i32, r.hi.y as i32],
            )
        })
        .collect();
    let links = crossings(&centers, &grid, &mut scene, margin)?;
    for link in &links {
        let request = spec.links.iter().find(|want| {
            (want.a == link.a && want.b == link.b) || (want.a == link.b && want.b == link.a)
        });
        let fix = match request {
            None => "Unexpected shortcut: seal the opening on both sides",
            Some(want) if want.gate && !link.gate => "Missing barrier: restore the gate body",
            Some(want) if !want.gate && link.gate => "Unexpected barrier: remove the extra gate",
            Some(_) => continue,
        };
        return Err(Issue::invalid(format!("{} to {}", link.a, link.b), fix));
    }
    if links.len() != spec.links.len() {
        return Err(Issue::invalid(
            "ports",
            "Missing connection: match the requested room openings",
        ));
    }

    let mut turns = check_navigation(project, &links, &centers, false, &solids)?;
    if links.iter().any(|l| l.gate) {
        let mut opened = project.clone();
        let gates: BTreeSet<_> = ids
            .iter()
            .filter(|(k, _)| k.starts_with("gate/") || k.starts_with("art/gate/"))
            .map(|(_, id)| id)
            .collect();
        opened.actors.retain(|actor| !gates.contains(&actor.id));
        turns += check_navigation(&opened, &links, &centers, true, &solids)?;
    }
    Ok(super::Traversal {
        solids,
        links,
        reserved_radius: margin.ceil() as u32,
        opening: OPENING as u32,
        turns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Status, game};
    use crate::scene::Physics;
    use crate::tilemap::RoomSpec;

    fn rectangle(name: &str, size: [f32; 2], [x, y]: [f32; 2]) -> Actor {
        let mut actor = Actor::new(
            name,
            Visual::Rect {
                color: "#214064".into(),
                size,
            },
        );
        actor.components.placement_mut().position = [x, y, 0.0];
        actor.components.set_physics(Physics {
            body: BodyKind::Static,
            ..Default::default()
        });
        actor
    }

    // A hand-built plan, independent of the prefab compiler. West, east, south, north.
    fn fixture() -> (Spec, Project, Ids) {
        let spec = Spec::default();
        let mut project = Project::starter("Clinic", Mode::TwoD);
        project.actors.clear();
        let mut ids = Ids::new();
        for (slot, x, y, doors) in [
            ("entry", 0., 0., [true, true, false, true]),
            ("gallery", -320., 0., [false, true, false, false]),
            ("bell", 320., 0., [true, false, false, false]),
            ("orchard", 0., 320., [false, false, true, false]),
        ] {
            let mut floor = rectangle(slot, [320.; 2], [x, y]);
            floor.components.remove("Body");
            floor.components.insert(Component::Room {
                room: RoomSpec {
                    size: [320.; 2],
                    camera: false,
                    stream: false,
                    ..Default::default()
                },
            });
            ids.insert(format!("room/{slot}/floor"), project.add_actor(floor));
            for (side, sign) in [-1., 1., -1., 1.].into_iter().enumerate() {
                let length = if side < 2 { 296. } else { 320. };
                let width = if doors[side] {
                    (length - 112.) * 0.5
                } else {
                    length
                };
                let n = if doors[side] { 2 } else { 1 };
                for i in 0..n {
                    let delta = width * 0.5 - length * 0.5 + i as f32 * (112. + width);
                    let (size, pos) = if side < 2 {
                        ([12., width], [x + sign * 154., y + delta])
                    } else {
                        ([width, 12.], [x + delta, y + sign * 154.])
                    };
                    let key = format!("room/{slot}/{side}-{i}");
                    ids.insert(key, project.add_actor(rectangle("Wall", size, pos)));
                }
            }
        }
        game::install(&spec, &mut project, &mut ids).unwrap();
        (spec, project, ids)
    }

    #[test]
    fn reconstructs_open_and_gated_lanes_independent_of_names_and_order() {
        let (spec, mut project, ids) = fixture();
        project.actors.reverse();
        project.actor_mut(&ids["room/entry/1-0"]).unwrap().name = "Plant bed".into();
        project.add_actor(Actor::blank("Extra decoration", Mode::TwoD));
        let edges = inspect(&spec, &project, &ids).unwrap();
        assert_eq!(edges.len(), 3);
        assert_eq!(edges.iter().filter(|e| e.gate).count(), 1);
        assert_eq!(
            (&edges[0].a[..], &edges[0].b[..], edges[0].gate),
            ("bell", "entry", true)
        );
    }

    #[test]
    fn every_wall_gate_and_interaction_point_matters() {
        let (spec, project, ids) = fixture();
        for (role, actor) in &ids {
            if role.starts_with("art/") {
                continue;
            }
            for axis in 0..2 {
                let mut changed = project.clone();
                changed
                    .actor_mut(actor)
                    .unwrap()
                    .components
                    .placement_mut()
                    .position[axis] += 1.;
                assert!(
                    inspect(&spec, &changed, &ids).is_err(),
                    "{role} axis {axis}"
                );
            }
        }
    }

    #[test]
    fn unknown_for_unmodeled_obstacles_masks_and_motion() {
        let (spec, project, ids) = fixture();
        for body in [BodyKind::Static, BodyKind::Dynamic, BodyKind::Kinematic] {
            let mut modified = project.clone();
            let mut block = rectangle("Crate", [100., 40.], [0., 150.]);
            block.components.set_physics(Physics {
                body,
                ..Default::default()
            });
            modified.add_actor(block);
            let issue = inspect(&spec, &modified, &ids).unwrap_err();
            assert_eq!(issue.status, Status::Unknown);
            assert_eq!(issue.subject, "Crate");
        }
        for i in 0..7 {
            let mut modified = project.clone();
            let gate = modified.actor_mut(&ids["gate/bell/entry"]).unwrap();
            match i {
                0 => gate.components.set_physics(Physics {
                    body: BodyKind::Static,
                    one_way: true,
                    ..Default::default()
                }),
                1 => gate.components.set_physics(Physics {
                    body: BodyKind::Static,
                    collision_mask: 0,
                    ..Default::default()
                }),
                2 => gate.components.placement_mut().stretch[0] = 0.5,
                3 => gate.components.placement_mut().rotation[2] = 45.0,
                4 => gate.components.placement_mut().position[1] = f32::NAN,
                5 => {
                    if let Some(Component::CharacterController { controller }) = modified
                        .actor_mut(&ids["player"])
                        .unwrap()
                        .components
                        .get_mut("CharacterController")
                    {
                        controller.step_offset = 12.0;
                    }
                }
                _ => {
                    if let Some(Component::Room { room }) = modified
                        .actor_mut(&ids["room/entry/floor"])
                        .unwrap()
                        .components
                        .get_mut("Room")
                    {
                        room.doorway.to.clone_from(&ids["room/bell/floor"]);
                    }
                }
            }
            assert_eq!(
                inspect(&spec, &modified, &ids).unwrap_err().status,
                Status::Unknown,
                "{i}"
            );
        }
    }

    #[test]
    fn trigger_filter_must_admit_the_player() {
        let (spec, mut project, ids) = fixture();
        project
            .physics
            .layers
            .set_collides(Mode::TwoD, 1, 1, false)
            .unwrap();
        assert!(
            inspect(&spec, &project, &ids)
                .unwrap_err()
                .message
                .contains("trigger")
        );
    }

    #[test]
    fn checking_both_sides_of_a_crossing_detects_an_exterior_leak() {
        let (spec, mut project, mut ids) = fixture();
        let wall = project.actor_mut(&ids["room/entry/2-0"]).unwrap();
        wall.components.set_visual(Visual::Rect {
            size: [104., 12.],
            color: "#288454".into(),
        });
        wall.components.placement_mut().position[0] = -108.;
        let piece = rectangle("New wall", [104., 12.], [108., -154.]);
        ids.insert("room/entry/2-1".into(), project.add_actor(piece));
        let issue = inspect(&spec, &project, &ids).unwrap_err();
        assert_eq!(issue.subject, "entry");
        assert!(issue.message.contains("Unpaired south"));
    }

    #[test]
    fn bypass_requires_room_to_turn_without_taking_the_flower() {
        let (spec, project, ids) = fixture();
        let mut scene = SceneEvidence::read(&project, &ids, &spec).unwrap();
        let center = Vec2::new(0., 320.);
        assert!(scene.can_skip(center, 12., 51.));
        assert!(!scene.can_skip(center, 29., 51.));
        let jut = rectangle("Barrier", [20., 20.], [100., 420.]);
        scene.walls.push(("barrier", Rect::solid(&jut).unwrap()));
        assert!(!scene.can_skip(center, 12., 51.));
    }

    #[test]
    fn a_changed_pickup_shape_or_non_player_collider_cannot_slip_through() {
        let (spec, mut project, mut ids) = fixture();
        let mut fake = rectangle("Blocker", [90., 90.], [0., 160.]);
        fake.components.remove("Body");
        fake.components.insert(Component::Collider {
            collider: crate::physics::ColliderSpec::from_look(),
        });
        let id = project.add_actor(fake);
        ids.insert("pickup/ghost".into(), id.clone());
        assert_eq!(
            inspect(&spec, &project, &ids).unwrap_err().status,
            Status::Unknown
        );
        project.actors.retain(|a| a.id != id);
        ids.remove("pickup/ghost");
        let flower = project.actor_mut(&ids["pickup/orchard"]).unwrap();
        flower.components.set_visual(Visual::Circle {
            color: "#ff7722".into(),
            radius: 150.,
        });
        assert_eq!(
            inspect(&spec, &project, &ids).unwrap_err().status,
            Status::Invalid
        );
    }

    #[test]
    fn physical_graph_can_refute_the_requested_graph() {
        let (mut spec, mut project, ids) = fixture();
        spec.links.iter_mut().find(|e| e.gate).unwrap().gate = false;
        assert_eq!(
            inspect(&spec, &project, &ids).unwrap_err().subject,
            "bell to entry"
        );
        spec.links.retain(|e| e.b != "bell");
        assert!(
            inspect(&spec, &project, &ids)
                .unwrap_err()
                .message
                .contains("shortcut")
        );
        let gate = project.actor_mut(&ids["gate/bell/entry"]).unwrap();
        gate.components.set_visual(Visual::Rect {
            color: "#141414".into(),
            size: [24., 32.],
        });
        assert!(
            inspect(&spec, &project, &ids)
                .unwrap_err()
                .message
                .contains("gap")
        );
    }

    #[test]
    fn zero_margin_and_grazing_a_corner_are_not_clear() {
        let obstacle = Rect {
            lo: Vec2::new(10., 2.),
            hi: Vec2::new(20., 5.),
        };
        let a = Vec2::ZERO;
        let b = Vec2::new(30., 0.);
        assert!(obstacle.touches(a, b, 2.0));
        assert!(obstacle.touches(b, a, 2.1));
        assert!(!obstacle.touches(a, b, 1.99));
        assert!(obstacle.touches(a, Vec2::new(8., 0.), 3.0));
        assert!(!obstacle.touches(a, Vec2::new(7., 0.), 3.0));
    }

    #[test]
    fn the_observed_wall_graze_fails_the_corner_sweep() {
        let (spec, mut project, ids) = fixture();
        let checked = measure(&spec, &project, &ids).unwrap();
        assert_eq!(checked.turns, 6);
        let scene = SceneEvidence::read(&project, &ids, &spec).unwrap();
        let (centers, _) = rooms(&spec, &scene).unwrap();
        project.world.navigation.agent_radius = 18.;
        let issue = check_navigation(&project, &checked.links, &centers, false, &checked.solids)
            .unwrap_err();
        assert_eq!(issue.status, Status::Unknown);
        assert!(issue.message.contains("turn"), "{issue}");
    }

    #[test]
    fn projected_mesh_endpoints_are_not_traversal_evidence() {
        let mut project = Project::starter("Blocked", Mode::TwoD);
        project.actors.clear();
        project.world.navigation.agent_radius = 18.;
        project.add_actor(rectangle("End stop", [12., 200.], [320., 0.]));
        let start = Vec2::ZERO;
        let end = Vec2::new(320., 0.);
        let mesh = nav::build_mesh(&project).unwrap();
        assert!(!mesh.point_in_mesh(end));
        assert!(
            nav::find_route(
                &mesh,
                start.into(),
                end.into(),
                &project.world.navigation,
                1
            )
            .is_some()
        );
        let links = [Link {
            a: "west".into(),
            b: "east".into(),
            gate: false,
        }];
        let centers = BTreeMap::from([("west", start), ("east", end)]);
        assert!(check_navigation(&project, &links, &centers, false, &BTreeMap::new()).is_err());
    }
}
