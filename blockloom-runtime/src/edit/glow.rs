//! Shaping a glow in the scene view: with the Glow tool a drag over the
//! selected luminous body lays a stroke down or takes one away, and a stroke's
//! points can be dragged about. A drag only moves the draft, which the world
//! draws as the real thing; the editor writes it down when it is let go.

use super::*;
use blockloom_core::luminous::{POINTS, STROKES, Stroke, place, simplify, whereabouts};
use blockloom_protocol::GlowBrush;

/// How close a press has to be to a point, and how far the pointer goes
/// between two of a stroke, in logical pixels.
const REACH_PX: f32 = 9.0;
const STEP_PX: f32 = 4.0;
/// Lines stand this much over the surface, in radii.
const OVER: f32 = 1.004;

const CUT: Color = Color::srgb(0.45, 0.75, 1.0);

/// A stroke being laid or a point being moved.
pub(super) struct Laying {
    actor: String,
    event: String,
    /// What the event had before.
    start: Vec<Stroke>,
    /// The stroke and point under the pointer, or a stroke drawn by hand.
    held: Option<(usize, usize)>,
    last: Vec2,
}

/// The body and the event that the tool works on.
struct Target<'a> {
    actor: &'a str,
    event: &'a str,
    strokes: &'a [Stroke],
    /// From the body's own frame to the world, and its radius there.
    pose: Transform,
    radius: f32,
}

fn target<'a>(
    engine: &'a Engine,
    editor: &'a SceneEditor,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) -> Option<Target<'a>> {
    if editor.view.tool != SceneTool::Glow || !engine.project.world.mode.is_3d() {
        return None;
    }
    let id = editor.selected.as_deref()?;
    let actor = engine.actor(id)?;
    let body = actor.components.luminous()?;
    let Some(Visual::Sphere { radius, .. }) = actor.visual() else {
        return None;
    };
    let event = (body.events.iter())
        .find(|e| e.id == editor.view.glow.event)
        .or(body.events.first())?;
    let mut pose = selected_transform(engine, editor, posed)?;
    // Where it is drawn: turned to the time that is looked at.
    let seconds = editor.view.glow.clock.unwrap_or(0.0);
    if let Some(turned) = body.turned(seconds) {
        pose.rotation *= Quat::from_rotation_y(turned.to_radians() as f32);
    }
    Some(Target {
        actor: id,
        event: &event.id,
        strokes: &event.strokes,
        radius: radius * pose.scale.abs().max_element(),
        pose,
    })
}

impl Target<'_> {
    fn out(&self, at: [f32; 2]) -> Vec3 {
        let way = self.pose.rotation * Vec3::from(place(at).as_vec3().to_array());
        self.pose.translation + way * self.radius * OVER
    }

    /// Where a ray meets the body, or with `near` the place on its edge that
    /// it passes nearest.
    fn met(&self, ray: Ray3d, near: bool) -> Option<[f32; 2]> {
        let to = self.pose.translation - ray.origin;
        let along = to.dot(*ray.direction);
        let aside = to - *ray.direction * along;
        let gap = self.radius * self.radius - aside.length_squared();
        if along <= 0.0 || (gap <= 0.0 && !near) {
            return None;
        }
        let normal = -(aside + *ray.direction * gap.max(0.0).sqrt());
        let own = self.pose.rotation.inverse() * normal.normalize_or(Vec3::NEG_Z);
        Some(whereabouts(own.as_dvec3().to_array().into()))
    }

    /// Whether a place on the body is on the side that is looked at.
    fn faces(&self, at: [f32; 2], lens: &Lens) -> bool {
        let point = self.out(at);
        let normal = point - self.pose.translation;
        match lens {
            Lens::Deep { transform, .. } => normal.dot(transform.translation() - point) > 0.0,
            Lens::Flat { .. } => normal.z > 0.0,
        }
    }

    fn point_under(&self, lens: &Lens, at: Vec2, px_scale: f32) -> Option<(usize, usize)> {
        let points = (self.strokes.iter().enumerate())
            .flat_map(|(i, s)| s.points.iter().enumerate().map(move |(k, p)| ((i, k), *p)));
        points
            .filter(|(_, p)| self.faces(*p, lens))
            .filter_map(|(held, p)| Some((lens.screen(self.out(p))?.distance(at), held)))
            .filter(|(off, _)| *off <= REACH_PX * px_scale)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, held)| held)
    }
}

/// The left button went down. Says whether the tool took it: beside the body
/// it picks like any other.
pub(super) fn press(
    engine: &mut Engine,
    editor: &mut SceneEditor,
    lens: &Lens,
    at: Vec2,
    px_scale: f32,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) -> bool {
    let Some(target) = target(engine, editor, posed) else {
        return false;
    };
    let brush = editor.view.glow.brush;
    let over = (brush == GlowBrush::Points)
        .then(|| target.point_under(lens, at, px_scale))
        .flatten();
    let Some(met) = lens.ray(at).and_then(|ray| target.met(ray, false)) else {
        return false;
    };
    let mut strokes = target.strokes.to_vec();
    let mut laying = Laying {
        actor: target.actor.to_string(),
        event: target.event.to_string(),
        start: strokes.clone(),
        held: over,
        last: at,
    };
    if brush == GlowBrush::Points && over.is_none() {
        // Longer at the end, or the first of them all.
        let width = editor.view.glow.width;
        match strokes.iter().rposition(|s| !s.erase) {
            Some(i) if strokes[i].points.len() < POINTS => {
                strokes[i].points.push(met);
                laying.held = Some((i, strokes[i].points.len() - 1));
            }
            Some(_) => return true,
            None => {
                strokes.push(Stroke {
                    points: vec![met],
                    width,
                    ..Stroke::default()
                });
                laying.held = Some((strokes.len() - 1, 0));
            }
        }
    } else if brush != GlowBrush::Points {
        if strokes.len() >= STROKES {
            editor.outbox.push(RuntimeMessage::Error {
                actor: String::new(),
                message: format!(
                    "A glow holds {STROKES} strokes: take some away, or add another glow"
                ),
            });
            return true;
        }
        strokes.push(Stroke {
            points: vec![met],
            width: editor.view.glow.width,
            erase: brush == GlowBrush::Erase,
            ..Stroke::default()
        });
    }
    set(engine, &laying, strokes);
    editor.laying = Some(laying);
    true
}

/// The pointer moved with the button down.
pub(super) fn follow(
    engine: &mut Engine,
    editor: &mut SceneEditor,
    lens: &Lens,
    at: Vec2,
    px_scale: f32,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) {
    let Some(laying) = &editor.laying else {
        return;
    };
    if at.distance(laying.last) < STEP_PX * px_scale {
        return;
    }
    let Some(target) = target(engine, editor, posed) else {
        cancel(engine, editor);
        return;
    };
    let held = laying.held;
    let Some(met) = (lens.ray(at)).and_then(|ray| target.met(ray, held.is_some())) else {
        return;
    };
    let mut strokes = target.strokes.to_vec();
    match held {
        Some((i, k)) => {
            if let Some(point) = strokes.get_mut(i).and_then(|s| s.points.get_mut(k)) {
                *point = met;
            }
        }
        None => {
            if let Some(stroke) = strokes.last_mut()
                && stroke.points.len() < POINTS * 4
            {
                stroke.points.push(met);
            }
        }
    }
    set(engine, laying, strokes);
    if let Some(laying) = &mut editor.laying {
        laying.last = at;
    }
}

/// Let go: tells the editor what the event looks like now.
pub(super) fn finish(engine: &mut Engine, editor: &mut SceneEditor) {
    let Some(laying) = editor.laying.take() else {
        return;
    };
    let Some(mut strokes) = strokes_of(engine, &laying) else {
        return;
    };
    if laying.held.is_none()
        && let Some(stroke) = strokes.last_mut()
    {
        stroke.points = simplify(&stroke.points, stroke.width * 0.12);
        stroke.points.truncate(POINTS);
    }
    for point in strokes.iter_mut().flat_map(|s| &mut s.points) {
        *point = point.map(|v| (v * 100.0).round() / 100.0 + 0.0);
    }
    if strokes != laying.start {
        set(engine, &laying, strokes.clone());
        editor.outbox.push(RuntimeMessage::GlowShaped {
            actor: laying.actor,
            glow: laying.event,
            was: laying.start,
            strokes,
        });
    }
}

pub(super) fn cancel(engine: &mut Engine, editor: &mut SceneEditor) {
    if let Some(mut laying) = editor.laying.take() {
        let start = std::mem::take(&mut laying.start);
        set(engine, &laying, start);
    }
}

fn strokes_of(engine: &Engine, laying: &Laying) -> Option<Vec<Stroke>> {
    let body = engine.actor(&laying.actor)?.components.luminous()?;
    let event = body.events.iter().find(|e| e.id == laying.event)?;
    Some(event.strokes.clone())
}

fn set(engine: &mut Engine, laying: &Laying, strokes: Vec<Stroke>) {
    engine.document = crate::watched::stamp();
    if let Some(event) = (engine.project.actor_mut(&laying.actor))
        .and_then(|a| a.components.luminous_mut())
        .and_then(|body| body.events.iter_mut().find(|e| e.id == laying.event))
    {
        event.strokes = strokes;
    }
}

/// The strokes as lines over the body, their points, and the brush under the
/// pointer.
pub(super) fn draw(
    handles: &mut Gizmos<HandleGizmos>,
    engine: &Engine,
    editor: &SceneEditor,
    lens: &Lens,
    px_scale: f32,
    posed: &Query<(&mut Transform, &mut PhysicsPose, &mut PrevPose)>,
) {
    let Some(target) = target(engine, editor, posed) else {
        return;
    };
    let brush = editor.view.glow.brush;
    let under = match (&editor.laying, editor.pointer) {
        (Some(laying), _) => laying.held,
        (None, Some(at)) if brush == GlowBrush::Points => target.point_under(lens, at, px_scale),
        _ => None,
    };
    for (i, stroke) in target.strokes.iter().enumerate() {
        let color = if stroke.erase { CUT } else { SELECTED };
        for pair in stroke.points.windows(2) {
            let [a, b] = [pair[0], pair[1]].map(place);
            let long = a.dot(b).clamp(-1.0, 1.0).acos();
            let steps = (long.to_degrees() / 4.0).ceil().max(1.0) as usize;
            let arc: Vec<[f32; 2]> = (0..=steps)
                .map(|n| whereabouts(a.lerp(b, n as f64 / steps as f64)))
                .collect();
            for piece in arc.windows(2) {
                if target.faces(piece[0], lens) && target.faces(piece[1], lens) {
                    handles.line(target.out(piece[0]), target.out(piece[1]), color);
                }
            }
        }
        if brush != GlowBrush::Points {
            continue;
        }
        for (k, point) in stroke.points.iter().enumerate() {
            if !target.faces(*point, lens) {
                continue;
            }
            let at = target.out(*point);
            let size = 5.0 * px_scale * lens.world_per_px(at);
            let facing = Isometry3d::new(at, Quat::from_rotation_arc(Vec3::Z, -lens.forward()));
            let color = if under == Some((i, k)) { HOVER } else { GRIP };
            handles.rect(facing, Vec2::splat(size * 2.0), color);
        }
    }
    if brush != GlowBrush::Points
        && editor.nav.is_none()
        && let Some(at) = editor.pointer_ray.and_then(|ray| target.met(ray, false))
    {
        let at = target.out(at);
        let normal = (at - target.pose.translation).normalize();
        let wide = editor.view.glow.width.to_radians().sin() * target.radius;
        let on = Isometry3d::new(at, Quat::from_rotation_arc(Vec3::Z, normal));
        let color = if brush == GlowBrush::Erase {
            CUT
        } else {
            HOVER
        };
        handles.circle(on, wide, color).resolution(48);
    }
}

#[cfg(test)]
mod tests;
