//! Shaping a corridor in the scene view: a grip on every knot, one above it
//! for its height, the handles of a knot set by hand, and one between each
//! two knots that adds another. A drag only moves the draft, drawn as lines;
//! the bake follows when it is let go, in the editor.

use super::*;
use blockloom_core::corridor::kernel::compile::{Ring, rings};
use blockloom_core::corridor::{Corridor, Knot, KnotMode, Path, Source, Trouble, source_key};

const DRAFT: Color = Color::srgb(0.98, 0.78, 0.35);
const WRONG: Color = Color::srgb(0.95, 0.30, 0.28);
/// How far above its knot the height grip sits, in logical pixels.
const RISE_PX: f32 = 34.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Part {
    Knot(u32),
    /// Straight up and down.
    Rise(u32),
    Back(u32),
    Ahead(u32),
    /// Between a knot and the next, by the piece of path they make.
    Between(usize),
}

/// A grip being dragged, and the path it started from.
pub(super) struct Shaping {
    base: String,
    start: Path,
    /// The path with the new knot in it, if the grip was one that adds one.
    from: Path,
    part: Part,
    /// Where the grip was, in the world.
    origin: Vec3,
    press: Option<Vec3>,
}

/// What the draft looks like, worked out again only when it changes.
#[derive(Default)]
pub(crate) struct Outline {
    of: Option<(Source, Result<Vec<Ring>, Trouble>)>,
}

fn selected<'a>(
    engine: &'a Engine,
    editor: &SceneEditor,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) -> Option<(&'a Corridor, Transform)> {
    let id = editor.selected.as_deref()?;
    if !engine.project.world.mode.is_3d() || !engine.has_component(id, "Corridor") {
        return None;
    }
    let corridor = engine.actor(id)?.components.corridor()?;
    Some((corridor, selected_transform(engine, editor, posed)?))
}

fn grip_at(path: &Path, pose: &Transform, lens: &Lens, px_scale: f32, part: Part) -> Option<Vec3> {
    let knot = |id: u32| path.index(id).map(|i| &path.knots[i]);
    let out = |p: [f32; 3]| pose.transform_point(Vec3::from(p));
    Some(match part {
        Part::Knot(id) => out(knot(id)?.at),
        Part::Rise(id) => {
            let at = out(knot(id)?.at);
            at + Vec3::Y * RISE_PX * px_scale * lens.world_per_px(at)
        }
        Part::Back(id) | Part::Ahead(id) => {
            let knot = knot(id)?;
            let handle = if part == Part::Back(id) {
                knot.back
            } else {
                knot.ahead
            };
            out((Vec3::from(knot.at) + Vec3::from(handle)).to_array())
        }
        Part::Between(piece) => {
            let cubic = *path.cubics().ok()?.get(piece)?;
            out(cubic.at(0.5).to_array().map(|v| v as f32))
        }
    })
}

/// The selected corridor's grips, and where each is in the world.
pub(super) fn grips(
    engine: &Engine,
    editor: &SceneEditor,
    lens: &Lens,
    px_scale: f32,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) -> Vec<(Part, Vec3)> {
    let Some((corridor, pose)) = selected(engine, editor, posed) else {
        return Vec::new();
    };
    let path = &corridor.source.path;
    let shaping = editor.drag.as_ref().is_some_and(|d| d.shaping.is_some());
    let mut parts = Vec::new();
    for knot in &path.knots {
        parts.extend([Part::Knot(knot.id), Part::Rise(knot.id)]);
        if knot.mode == KnotMode::Smooth {
            parts.extend([Part::Back(knot.id), Part::Ahead(knot.id)]);
        }
    }
    let at = |part| Some((part, grip_at(path, &pose, lens, px_scale, part)?));
    let mut out: Vec<_> = parts.into_iter().filter_map(at).collect();
    if !shaping && let Ok(cubics) = path.cubics() {
        out.extend(cubics.iter().enumerate().map(|(i, cubic)| {
            let middle = cubic.at(0.5).to_array().map(|v| v as f32);
            (Part::Between(i), pose.transform_point(Vec3::from(middle)))
        }));
    }
    out
}

/// A grip was pressed. Answers the drag it starts.
pub(super) fn press(
    engine: &mut Engine,
    actor: &str,
    pose: &Transform,
    lens: &Lens,
    px_scale: f32,
    part: Part,
    ray: Option<Ray3d>,
) -> Option<Shaping> {
    let corridor = engine.project.actor_mut(actor)?.components.corridor_mut()?;
    let start = corridor.source.path.clone();
    let mut shaping = Shaping {
        base: source_key(&corridor.source),
        from: start.clone(),
        start,
        part,
        origin: Vec3::ZERO,
        press: None,
    };
    if let Part::Between(piece) = part {
        shaping.part = Part::Knot(add_between(&mut shaping.from, piece)?);
        corridor.source.path = shaping.from.clone();
    }
    shaping.origin = grip_at(&shaping.from, pose, lens, px_scale, shaping.part)?;
    shaping.press = ray.and_then(|ray| meets(&shaping, lens, ray));
    Some(shaping)
}

/// A knot in the middle of a piece. Between two that work out their own
/// handles it does too, so the path stays easy to bend.
fn add_between(path: &mut Path, piece: usize) -> Option<u32> {
    let next = (piece + 1) % path.knots.len();
    let auto = [piece, next].map(|i| path.knots[i].mode == KnotMode::Auto);
    if auto != [true, true] {
        return path.insert(piece, 0.5);
    }
    let middle = path.cubics().ok()?.get(piece)?.at(0.5);
    let (width, bank) = path.between(piece, 0.5);
    let id = path.push(Knot {
        width: width as f32,
        bank: bank as f32,
        ..Knot::at(middle.to_array().map(|v| v as f32))
    });
    let knot = path.knots.pop()?;
    path.knots.insert(piece + 1, knot);
    Some(id)
}

/// Where a pointer's ray meets what the grip slides on: the level it is at,
/// or the view when that is seen edge on; straight up for a height grip.
fn meets(shaping: &Shaping, lens: &Lens, ray: Ray3d) -> Option<Vec3> {
    if let Part::Rise(_) = shaping.part {
        let along = closest_on_line(shaping.origin, Vec3::Y, ray)?;
        return Some(shaping.origin + Vec3::Y * along);
    }
    let normal = if ray.direction.y.abs() > 0.1 {
        Vec3::Y
    } else {
        lens.forward()
    };
    let t = ray.intersect_plane(shaping.origin, InfinitePlane3d::new(normal))?;
    Some(ray.get_point(t))
}

/// Moves the draft to where the pointer has the grip.
pub(super) fn slide(
    engine: &mut Engine,
    shaping: &Shaping,
    actor: &str,
    pose: &Transform,
    lens: &Lens,
    ray: Ray3d,
    grid: Option<f32>,
) {
    let (Some(press), Some(now)) = (shaping.press, meets(shaping, lens, ray)) else {
        return;
    };
    if now.distance_squared(press) < 1e-12 {
        // Not moved, so not an edit: there and back would leave float noise.
        return set(engine, actor, shaping.from.clone());
    }
    let inward = pose.compute_affine().inverse();
    let mut path = shaping.from.clone();
    let (Part::Knot(id) | Part::Rise(id) | Part::Back(id) | Part::Ahead(id)) = shaping.part else {
        return;
    };
    let Some(i) = path.index(id) else {
        return;
    };
    let knot = &mut path.knots[i];
    match shaping.part {
        Part::Knot(_) | Part::Rise(_) => {
            let was = pose.transform_point(Vec3::from(knot.at));
            let mut at = was + (now - press);
            if let Some(grid) = grid {
                let axes: &[usize] = match shaping.part {
                    Part::Rise(_) => &[1],
                    _ => &[0, 2],
                };
                for &axis in axes {
                    at[axis] = snap(at[axis], grid);
                }
            }
            knot.at = inward.transform_point3(at).to_array();
        }
        _ => {
            let to = inward.transform_point3(shaping.origin + (now - press)) - Vec3::from(knot.at);
            let (own, other) = match shaping.part {
                Part::Back(_) => (&mut knot.back, &mut knot.ahead),
                _ => (&mut knot.ahead, &mut knot.back),
            };
            if to.length() < 1e-3 {
                return;
            }
            *own = to.to_array();
            // The far side stays in line, and as long as it was.
            *other = (-to.normalize() * Vec3::from(*other).length()).to_array();
        }
    }
    set(engine, actor, path);
}

fn set(engine: &mut Engine, actor: &str, path: Path) {
    engine.document = crate::watched::stamp();
    if let Some(corridor) = engine
        .project
        .actor_mut(actor)
        .and_then(|a| a.components.corridor_mut())
    {
        corridor.source.path = path;
    }
}

/// Let go: tells the editor the path the drag left, and what it was before.
pub(super) fn finish(engine: &Engine, shaping: Shaping, actor: String) -> Option<RuntimeMessage> {
    let path = &engine.actor(&actor)?.components.corridor()?.source.path;
    (*path != shaping.start).then(|| RuntimeMessage::CorridorShaped {
        actor,
        base: shaping.base,
        path: path.clone(),
    })
}

pub(super) fn cancel(engine: &mut Engine, shaping: Shaping, actor: &str) {
    set(engine, actor, shaping.start);
}

/// The selected corridor's lines: its middle, and its edges too while they
/// aren't what is drawn. A draft that can't be baked shows where it fails.
pub(super) fn draw(
    lines: &mut Gizmos,
    handles: &mut Gizmos<HandleGizmos>,
    engine: &Engine,
    editor: &SceneEditor,
    outline: &mut Outline,
    lens: &Lens,
    px_scale: f32,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) {
    let Some((corridor, pose)) = selected(engine, editor, posed) else {
        outline.of = None;
        return;
    };
    if outline
        .of
        .as_ref()
        .is_none_or(|(of, _)| *of != corridor.source)
    {
        let made = rings(&corridor.source);
        outline.of = Some((corridor.source.clone(), made));
    }
    let Some((_, made)) = &outline.of else {
        return;
    };
    let out = |p: [f64; 3]| pose.transform_point(Vec3::from(p.map(|v| v as f32)));
    let draft = corridor.is_draft();
    match made {
        Ok(rings) => {
            let color = if draft { DRAFT } else { SELECTED };
            handles.linestrip(rings.iter().map(|r| out(r.place.to_array())), color);
            if draft {
                let (lo, hi) = reach(&corridor.source);
                for x in [lo, hi] {
                    let edge = rings.iter().map(|r| {
                        let side = r.place + r.frame.right * f64::from(x) * r.width;
                        out(side.to_array())
                    });
                    lines.linestrip(edge, color);
                }
            }
        }
        Err(trouble) => {
            for cubic in corridor.source.path.cubics().unwrap_or_default() {
                let points = (0..=16).map(|i| out(cubic.at(f64::from(i) / 16.0).to_array()));
                handles.linestrip(points, WRONG);
            }
            let knot = trouble.knot.and_then(|id| {
                let path = &corridor.source.path;
                Some(path.knots[path.index(id)?].at)
            });
            if let Some(place) = trouble.place.or(knot) {
                let at = out(place.map(f64::from));
                let size = 14.0 * px_scale * lens.world_per_px(at);
                handles.sphere(Isometry3d::from_translation(at), size, WRONG);
            }
        }
    }
    let path = &corridor.source.path;
    let held = editor.drag.as_ref().and_then(|d| d.shaping.as_ref());
    for (part, at) in grips(engine, editor, lens, px_scale, posed) {
        let active = match (held, editor.hover) {
            (Some(shaping), _) => shaping.part == part,
            (None, Some(Handle::Corridor(over))) => over == part,
            _ => false,
        };
        let color = if active { HOVER } else { GRIP };
        let size = 5.0 * px_scale * lens.world_per_px(at);
        let facing = Isometry3d::new(at, Quat::from_rotation_arc(Vec3::Z, -lens.forward()));
        match part {
            Part::Knot(_) => {
                handles.rect(facing, Vec2::splat(size * 2.4), color);
            }
            Part::Rise(id) => {
                if let Some(i) = path.index(id) {
                    let foot = pose.transform_point(Vec3::from(path.knots[i].at));
                    handles
                        .arrow(foot, at, if active { HOVER } else { AXIS_COLORS[1] })
                        .with_tip_length(size * 1.6);
                }
            }
            Part::Back(id) | Part::Ahead(id) => {
                if let Some(i) = path.index(id) {
                    let from = pose.transform_point(Vec3::from(path.knots[i].at));
                    handles.line(from, at, color.with_alpha(0.7));
                }
                handles.circle(facing, size, color).resolution(12);
            }
            Part::Between(_) => {
                handles.line(at - lens.right() * size, at + lens.right() * size, color);
                handles.line(at - Vec3::Y * size, at + Vec3::Y * size, color);
            }
        }
    }
}

/// The middle of a corridor's knots in the world, and how far they reach.
pub(super) fn middle(path: &Path, pose: &Transform) -> Option<(Vec3, f32)> {
    let mut knots = path
        .knots
        .iter()
        .map(|knot| pose.transform_point(Vec3::from(knot.at)));
    let first = knots.next()?;
    let (lo, hi) = knots.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    Some(((lo + hi) / 2.0, lo.distance(hi) / 2.0))
}

/// How far the profile goes to either side.
fn reach(source: &Source) -> (f32, f32) {
    source
        .profile
        .strips
        .iter()
        .flat_map(|s| &s.points)
        .fold((0.0, 0.0), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::components::ActorComponent;
    use blockloom_core::corridor::Preset;
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::scene::Mode;

    /// Seen from the front, a pixel to the centimetre.
    const LENS: Lens = Lens::Flat {
        center: Vec2::ZERO,
        scale: 100.0,
        size: Vec2::new(4000.0, 2000.0),
    };

    fn bench() -> (Engine, String, Transform) {
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        let mut project = Project::starter("Scene", Mode::ThreeD);
        let mut actor = Actor::new(
            "Road",
            Visual::Sphere {
                color: String::new(),
                radius: 1.0,
            },
        );
        let mut corridor = Corridor::starter(Preset::Road);
        corridor.source.path =
            Path::through([[-10.0, 0.0, 0.0], [0.0, 1.0, 0.0], [10.0, 0.0, 0.0]]);
        actor.components.insert(ActorComponent::Corridor {
            corridor: Box::new(corridor),
        });
        let id = project.add_actor(actor);
        engine.project = project;
        // Moved, turned half about and twice as big, so a mix of spaces shows.
        let pose = Transform::from_xyz(3.0, 1.0, 0.0)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::PI))
            .with_scale(Vec3::splat(2.0));
        (engine, id, pose)
    }

    fn path(engine: &Engine, id: &str) -> Path {
        let corridor = engine.actor(id).unwrap().components.corridor().unwrap();
        corridor.source.path.clone()
    }

    /// Presses a grip and drags it `by` in the world.
    fn drag(
        engine: &mut Engine,
        id: &str,
        pose: &Transform,
        part: Part,
        by: Vec2,
        grid: Option<f32>,
    ) -> Shaping {
        let from = grip_at(&path(engine, id), pose, &LENS, 1.0, part).unwrap();
        let ray = |at: Vec3| LENS.ray(LENS.screen(at).unwrap()).unwrap();
        let shaping = press(engine, id, pose, &LENS, 1.0, part, Some(ray(from))).unwrap();
        slide(
            engine,
            &shaping,
            id,
            pose,
            &LENS,
            ray(from + by.extend(0.0)),
            grid,
        );
        shaping
    }

    #[test]
    fn a_knot_goes_where_it_is_dragged_in_the_corridors_own_space() {
        let (mut engine, id, pose) = bench();
        let before = path(&engine, &id);
        let base = source_key(
            &engine
                .actor(&id)
                .unwrap()
                .components
                .corridor()
                .unwrap()
                .source,
        );
        let end = before.knots[2].id;
        let shaping = drag(
            &mut engine,
            &id,
            &pose,
            Part::Knot(end),
            Vec2::new(4.0, 2.0),
            None,
        );
        let after = path(&engine, &id);
        // Half the size and the other way round.
        assert!(Vec3::from(after.knots[2].at).distance(Vec3::new(8.0, 1.0, 0.0)) < 0.02);
        assert_eq!(after.knots[..2], before.knots[..2]);
        let told = finish(&engine, shaping, id.clone()).unwrap();
        assert_eq!(
            told,
            RuntimeMessage::CorridorShaped {
                actor: id,
                base,
                path: after
            }
        );
    }

    #[test]
    fn a_height_grip_only_lifts_and_snaps() {
        let (mut engine, id, pose) = bench();
        let middle = path(&engine, &id).knots[1].id;
        // At 3 in the world: up 0.9 is 3.9, the half metre nearest is 4.
        drag(
            &mut engine,
            &id,
            &pose,
            Part::Rise(middle),
            Vec2::new(5.0, 0.9),
            Some(0.5),
        );
        let at = Vec3::from(path(&engine, &id).knots[1].at);
        assert!(at.distance(Vec3::new(0.0, 1.5, 0.0)) < 1e-3, "{at}");
    }

    #[test]
    fn a_handle_turns_the_one_across_from_it_and_leaves_its_length() {
        let (mut engine, id, pose) = bench();
        let knot = {
            let corridor = engine.project.actor_mut(&id).unwrap();
            let corridor = corridor.components.corridor_mut().unwrap();
            let knot = &mut corridor.source.path.knots[1];
            knot.mode = KnotMode::Smooth;
            knot.back = [-2.0, 0.0, 0.0];
            knot.ahead = [3.0, 0.0, 0.0];
            knot.id
        };
        drag(
            &mut engine,
            &id,
            &pose,
            Part::Ahead(knot),
            Vec2::new(6.0, 6.0),
            None,
        );
        let knot = path(&engine, &id).knots[1].clone();
        assert!(Vec3::from(knot.ahead).distance(Vec3::new(0.0, 3.0, 0.0)) < 0.02);
        assert!(Vec3::from(knot.back).distance(Vec3::new(0.0, -2.0, 0.0)) < 0.02);
    }

    #[test]
    fn a_grip_between_adds_a_knot_and_escape_takes_it_away() {
        let (mut engine, id, pose) = bench();
        let before = path(&engine, &id);
        let shaping = drag(
            &mut engine,
            &id,
            &pose,
            Part::Between(0),
            Vec2::new(0.0, 2.0),
            None,
        );
        let more = path(&engine, &id);
        assert_eq!(more.knots.len(), 4);
        assert_eq!(more.knots[0], before.knots[0]);
        assert!(
            before.index(more.knots[1].id).is_none(),
            "a number of its own"
        );
        cancel(&mut engine, shaping, &id);
        assert_eq!(path(&engine, &id), before);

        // Pressed and let go without moving, an old knot is no edit.
        let still = drag(
            &mut engine,
            &id,
            &pose,
            Part::Knot(before.knots[0].id),
            Vec2::ZERO,
            None,
        );
        assert_eq!(finish(&engine, still, id), None);
    }
}
