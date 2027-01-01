//! What the editor's Planets panel sees and does in the scene: the view
//! from orbit, the brush over the ground, lines for tiles, seams, what can
//! be stood on and the pull, and a few numbers about all of that.

use super::draw::{Drawn, Overlay};
use super::solid::Solid;
use super::{Live, Planets, outlook};
use crate::edit::{SceneEditor, editing};
use crate::engine::Engine;
use crate::world::WorldCamera;
use bevy::math::DVec3;
use bevy::prelude::*;
use blockloom_core::planet::kernel::gravity::Fall;
use blockloom_core::planet::kernel::sphere::{self, Tile};
use blockloom_core::planet::kernel::{Ground, mesh};
use blockloom_protocol::{PlanetReport, RuntimeMessage, SceneTool};

/// Seconds the view takes to orbit and back.
const AWAY: f32 = 2.5;
/// Frames between looks for seams, which goes through every corner shown.
const SEAMS_EVERY: u32 = 20;
const BRUSH: Color = Color::srgb(0.55, 0.85, 1.0);
const STOOD: Color = Color::srgb(0.35, 0.9, 0.45);
const EDGE: Color = Color::srgba(1.0, 1.0, 1.0, 0.35);
const GAP: Color = Color::srgb(1.0, 0.2, 0.2);
const PULL: Color = Color::srgb(1.0, 0.75, 0.2);

/// The last numbers, for the status the editor is sent.
#[derive(Resource, Default)]
pub(crate) struct Report {
    pub report: Option<Box<PlanetReport>>,
    seams: Vec<[DVec3; 2]>,
    since: u32,
}

/// The view's way to orbit or back.
#[derive(Default)]
pub(crate) struct Trip {
    out: bool,
    /// Where it was before, to go back to.
    home: Option<Transform>,
    from: Transform,
    to: Transform,
    gone: f32,
    going: bool,
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<Report>().add_systems(
        Update,
        (travel, brush, lines, report)
            .chain()
            .after(crate::edit::interact)
            .before(crate::edit::apply_view)
            .run_if(any_planet),
    );
}

fn any_planet(planets: Res<Planets>) -> bool {
    !planets.all.is_empty() || planets.is_changed()
}

/// The planet the panel has open where it is shown, or the one the scene
/// stands on.
fn open(engine: &Engine, planets: &Planets) -> Option<Live> {
    let body = engine.planet_watch.body.as_deref()?;
    let (live, frame) = (planets.all.iter())
        .find(|p| p.body == body)
        .and_then(|p| Some((p, planets.seen(body)?)))
        .or_else(|| planets.home().map(|p| (p, p.frame)))?;
    Some(Live {
        frame,
        ..live.clone()
    })
}

fn travel(
    time: Res<Time<Real>>,
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    mut editor: ResMut<SceneEditor>,
    mut trip: Local<Trip>,
) {
    if !editing(&engine, &editor) {
        *trip = Trip::default();
        return;
    }
    let out = engine.planet_watch.from_orbit;
    if out != trip.out {
        let now = editor.eye();
        let Some(live) = open(&engine, &planets) else {
            return;
        };
        trip.out = out;
        trip.from = now;
        trip.to = if out {
            trip.home.get_or_insert(now);
            outlook::over_all(&live, now.translation, editor.fov())
        } else {
            trip.home.take().unwrap_or(now)
        };
        (trip.gone, trip.going) = (0.0, true);
    }
    if !trip.going {
        return;
    }
    let Some(live) = open(&engine, &planets) else {
        return;
    };
    // A hand on the camera has it.
    if editor.steering() {
        trip.going = false;
        return;
    }
    trip.gone += time.delta_secs() / AWAY;
    let t = trip.gone.min(1.0);
    let at = outlook::glide(&live, &trip.from, &trip.to, t * t * (3.0 - 2.0 * t));
    let focus = (at.translation - live.frame.at.as_vec3()).length();
    editor.put_eye(at, trip.out.then_some(focus));
    trip.going = t < 1.0;
}

/// Follows the pointer over the ground and hands what it went over to the
/// editor, which writes it down.
fn brush(
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    mut editor: ResMut<SceneEditor>,
    mut stroke: Local<Option<(String, Vec<DVec3>)>>,
    mut gizmos: Gizmos<crate::edit::HandleGizmos>,
) {
    if !editing(&engine, &editor) || editor.view.tool != SceneTool::Planet {
        *stroke = None;
        return;
    }
    let size = engine.planet_watch.brush;
    let under = editor.pointer_ray.and_then(|ray| {
        let (live, hit) = planets.cast(ray.origin, *ray.direction, 1e7)?;
        Some((live, hit.at))
    });
    if let Some((live, at)) = under {
        ring(&mut gizmos, live, at, size.max(1.0), BRUSH);
        if editor.brushing {
            let (body, points) = stroke.get_or_insert_with(|| (live.body.clone(), Vec::new()));
            let far = points
                .last()
                .is_none_or(|p| p.distance(at) > (size * 0.25).max(0.5));
            if *body == live.body && far && points.len() < 512 {
                points.push(at);
            }
        }
    }
    if let Some((body, points)) = stroke.as_ref()
        && let Some(live) = planets.all.iter().find(|p| p.body == *body)
    {
        for at in points {
            ring(
                &mut gizmos,
                live,
                *at,
                size.max(1.0),
                BRUSH.with_alpha(0.35),
            );
        }
    }
    if !editor.brushing
        && let Some((body, points)) = stroke.take()
        && !points.is_empty()
    {
        editor.tell(RuntimeMessage::PlanetStroke {
            body,
            points: points.iter().map(|p| p.to_array()).collect(),
        });
    }
}

/// A ring lying on the ground.
fn ring<C: GizmoConfigGroup>(
    gizmos: &mut Gizmos<C>,
    live: &Live,
    at: DVec3,
    size: f64,
    color: Color,
) {
    let (east, north) = sphere::ground_axes(at.normalize());
    let radius = live.ground.radius();
    let points = (0..=48).map(|k| {
        let (s, c) = (f64::from(k) / 48.0 * std::f64::consts::TAU).sin_cos();
        let way = (at + (east * c + north * s) * size).normalize();
        live.scene(way * (radius + live.ground.height(way) + 0.15))
    });
    gizmos.linestrip(points, color);
}

fn edge(live: &Live, ground: &Ground, tile: &Tile, over: f64) -> Vec<Vec3> {
    const N: i64 = 32;
    let sides = [[0, 0, 1, 0], [N, 0, 0, 1], [N, N, -1, 0], [0, N, 0, -1]];
    let mut all = Vec::with_capacity(17);
    for [i, j, x, y] in sides {
        for k in 0..4 {
            let way = tile.corner(i + x * k * N / 4, j + y * k * N / 4);
            all.push(live.scene(way * (ground.radius() + ground.height(way) + over)));
        }
    }
    all.push(all[0]);
    all
}

#[allow(clippy::too_many_arguments)]
fn lines(
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    drawn: Option<Res<Drawn>>,
    solid: Res<Solid>,
    mut overlay: ResMut<Overlay>,
    mut found: ResMut<Report>,
    cameras: Query<&Transform, With<WorldCamera>>,
    mut gizmos: Gizmos,
    mut was: Local<blockloom_protocol::PlanetWatch>,
) {
    let watch = &engine.planet_watch;
    // Something else, like a trial, may show them too.
    if *was != *watch {
        was.clone_from(watch);
        *overlay = Overlay {
            levels: watch.levels,
            seams: watch.seams,
            support: watch.support,
            gravity: watch.gravity,
        };
    }
    let Some(live) = open(&engine, &planets).or_else(|| planets.home().cloned()) else {
        return;
    };
    let live = &live;
    let Some(eye) = cameras.iter().next().map(|c| c.translation) else {
        return;
    };
    let sheet = drawn.as_ref().and_then(|d| d.sheets.get(&live.body));
    if overlay.seams
        && let Some(sheet) = sheet
    {
        found.since += 1;
        if found.since >= SEAMS_EVERY {
            found.since = 0;
            found.seams = open_edges(live, sheet);
        }
        for tile in sheet.cut.leaves() {
            gizmos.linestrip(edge(live, &live.ground, &tile, 0.3), EDGE);
        }
        for [a, b] in &found.seams {
            gizmos.line(live.scene(*a), live.scene(*b), GAP);
        }
    }
    if overlay.support {
        for tile in solid.tiles(&live.body) {
            gizmos.linestrip(edge(live, &live.ground, &tile, 0.12), STOOD);
        }
    }
    if overlay.gravity {
        pulls(&mut gizmos, &planets, live, eye);
    }
}

/// Arrows the way things fall round the eye, as long as the pull is strong.
fn pulls(gizmos: &mut Gizmos, planets: &Planets, live: &Live, eye: Vec3) {
    let local = live.local(eye);
    let (radius, far) = (live.ground.radius(), local.length());
    let high = (far - radius).max(4.0);
    let step = (high * 0.35).min(radius * 0.35);
    let middle = local.normalize_or(DVec3::Y);
    let (east, north) = sphere::ground_axes(middle);
    for i in -3..=3 {
        for j in -3..=3 {
            let side = (east * f64::from(i) + north * f64::from(j)) * step;
            let way = (middle * radius + side).normalize();
            let ground = radius + live.ground.height(way);
            for over in [0.15, 0.6] {
                let at = live.scene(way * (ground + high * over));
                let Some(pull) = planets.fall(at).as_ref().and_then(Fall::pull) else {
                    gizmos.sphere(at, (step * 0.03) as f32, GAP);
                    continue;
                };
                let long = (step * 0.03) as f32;
                gizmos.arrow(at, at + pull.as_vec3() * long, PULL);
            }
        }
    }
}

/// Edges of what is on screen that meet nothing. The rim of an open dig
/// site is closed by its own walls, so those are left out.
fn open_edges(live: &Live, sheet: &super::draw::Sheet) -> Vec<[DVec3; 2]> {
    let mut all = mesh::seams(sheet.patches(), mesh::grid(live.ground.radius()));
    all.retain(|[a, b]| {
        let middle = (*a + *b) * 0.5;
        !(live.ground.dug()).any(|v| sheet.cut.opens(v) && v.reaches(middle, v.step() * 2.0))
    });
    all
}

fn report(
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    drawn: Option<Res<Drawn>>,
    solid: Res<Solid>,
    mut found: ResMut<Report>,
    cameras: Query<&Transform, With<WorldCamera>>,
    mut frame: Local<u32>,
) {
    *frame += 1;
    let Some(live) = open(&engine, &planets) else {
        if found.report.is_some() {
            found.report = None;
        }
        return;
    };
    let live = &live;
    if !frame.is_multiple_of(10) {
        return;
    }
    let sheet = drawn.as_ref().and_then(|d| d.sheets.get(&live.body));
    let stats = sheet.map(|s| s.stats).unwrap_or_default();
    let eye = cameras.iter().next().map_or(Vec3::ZERO, |c| c.translation);
    let local = live.local(eye);
    let fall = planets.fall(eye);
    let pull = (fall.as_ref()).and_then(|f| f.pull()).map(|p| p.length());
    let report = PlanetReport {
        body: live.body.clone(),
        tiles: stats.tiles,
        hidden: stats.hidden,
        triangles: stats.triangles,
        waiting: stats.missing + stats.coming,
        finest: stats.finest,
        megabytes: stats.megabytes,
        coarser: stats.allowed,
        seams: engine.planet_watch.seams.then_some(found.seams.len()),
        whole: sheet.is_some_and(|s| s.cut.leaves().iter().all(|t| s.has(t))),
        stood_on: solid.stats.laid,
        late: solid.stats.late,
        fall: fall.as_ref().map_or("scene", Fall::word).to_string(),
        pull: pull.unwrap_or(0.0),
        height: live.over(local),
        at: sphere::lat_lon(local.normalize_or(DVec3::Y)),
        changes: live.edits.all.len(),
        sky: planets.sky.trouble().to_string(),
    };
    if found.report.as_deref() != Some(&report) {
        found.report = Some(Box::new(report));
    }
}
