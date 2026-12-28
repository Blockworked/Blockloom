//! The cutscene open in the editor, in the scene view: either the view looks
//! through the reel's camera, or it stays the editor's own and draws the
//! camera moves. Steering the view takes the camera from the reel where it
//! stands, so a shot can be reframed from what it shows and keyed again.

use super::*;
use crate::cinematic::shot_pose;
use crate::volumes::VolumeRun;
use blockloom_core::cinematic::{CameraPose, Cutscene, Shot};
use blockloom_protocol::{CutsceneView, SceneCamera};

const PATH: Color = Color::srgb(0.98, 0.60, 0.24);
const PLAYHEAD: Color = Color::srgb(1.0, 0.84, 0.04);
/// How deep a drawn camera is, in 3D metres and in 2D pixels.
const DEPTH: f32 = 0.6;
const DEPTH_2D: f32 = 24.0;

#[derive(Default)]
pub(super) struct Reel {
    view: Option<CutsceneView>,
    /// The editor's own cameras, while the reel has the view.
    own: Option<(Fly, Flat)>,
    /// The volume weights are the reel's.
    graded: bool,
    /// The camera last frame, and as the editor last heard of it.
    last: Option<SceneCamera>,
    told: Option<SceneCamera>,
}

impl SceneEditor {
    /// Opens a reel in the view, moves through it, or closes it.
    pub fn show_reel(&mut self, view: Option<CutsceneView>) {
        if !view.as_ref().is_some_and(|view| view.follow)
            && let Some((fly, flat)) = self.reel.own.take()
        {
            self.fly = fly;
            self.flat = flat;
        }
        if view.is_none() {
            self.fly.fov = FOV;
            self.reel.last = None;
            self.reel.told = None;
        }
        self.reel.view = view;
    }

    pub(super) fn following(&self) -> bool {
        self.reel.view.as_ref().is_some_and(|view| view.follow)
    }

    pub(super) fn reel_playing(&self) -> bool {
        self.reel.view.as_ref().is_some_and(|view| view.playing)
    }

    /// Steering takes the camera over from the reel, at its angle of view.
    pub(super) fn steer_away(&mut self, motion: Vec2, notches: f32) {
        let flying = ["KeyW", "KeyA", "KeyS", "KeyD", "KeyE", "KeyQ"];
        let steered = notches != 0.0
            || self.frame
            || (self.nav.is_some() && (motion != Vec2::ZERO || self.held(&flying)));
        if let Some(view) = self.reel.view.as_mut().filter(|v| v.follow && steered) {
            view.follow = false;
            view.playing = false;
            self.reel.own = None;
            self.fly.roll = 0.0;
        }
    }

    fn look_through(&mut self, pose: &CameraPose, mode: Mode) {
        self.reel.own.get_or_insert((self.fly, self.flat));
        let position = Vec3::from(pose.position);
        if mode == Mode::TwoD {
            self.flat.center = position.truncate();
            return;
        }
        let (yaw, pitch, roll) = Quat::from_array(pose.rotation).to_euler(EulerRot::YXZ);
        let fly = &mut self.fly;
        fly.position = position;
        fly.yaw = yaw;
        fly.pitch = pitch;
        fly.roll = roll;
        fly.fov = pose.fov.unwrap_or(FOV);
        if let Some(look) = pose.look {
            fly.focus = position.distance(Vec3::from(look)).max(0.5);
        }
    }

    fn scene_camera(&self, mode: Mode) -> SceneCamera {
        let following = self.following();
        if mode == Mode::TwoD {
            let at = self.flat.center;
            return SceneCamera {
                position: [at.x, at.y, 0.0],
                look: [at.x, at.y, -1.0],
                roll: 0.0,
                fov: FOV,
                following,
            };
        }
        SceneCamera {
            position: self.fly.position.to_array(),
            look: self.fly.pivot().to_array(),
            // A key's roll turns about where it looks, the other way round.
            roll: -self.fly.roll.to_degrees(),
            fov: self.fly.fov,
            following,
        }
    }
}

fn open<'a>(engine: &'a Engine, view: &CutsceneView) -> Option<&'a Cutscene> {
    let reels = &engine.project.world.cutscenes;
    reels
        .iter()
        .find(|reel| reel.name.eq_ignore_ascii_case(&view.name))
}

/// Runs the open reel's clock and, while the view follows it, puts the
/// camera and the volume weights where the reel has them.
pub fn follow(
    engine: NonSend<Engine>,
    mut editor: ResMut<SceneEditor>,
    dimension: Res<Dimension>,
    real: Res<Time<Real>>,
    mut volumes: ResMut<VolumeRun>,
    actors: Query<(&ActorId, &Transform), Without<WorldCamera>>,
) {
    let idle = editing(&engine, &editor);
    if editor.reel.view.is_none() && !editor.reel.graded {
        return;
    }
    let editor = editor.as_mut();
    if !idle {
        // The run has the weights now, and a fresh world has none.
        editor.reel.graded = false;
        if let Some(view) = &mut editor.reel.view {
            view.playing = false;
        }
        return;
    }
    let mut weights = HashMap::new();
    let reel = editor.reel.view.as_ref().and_then(|v| open(&engine, v));
    if let (Some(reel), Some(view)) = (reel, &mut editor.reel.view) {
        if view.playing {
            view.time += real.delta_secs();
            view.playing = view.time < reel.length();
        }
        view.time = view.time.clamp(0.0, reel.length());
        if view.follow {
            let (time, (shot, local)) = (view.time, reel.shot_at(view.time));
            for (name, weight) in reel.volumes_at(time) {
                for id in crate::cinematic::volume_targets(&engine, name) {
                    weights.insert(id, weight);
                }
            }
            // A shot with no camera leaves the last frame up, as it does in
            // a run.
            let stands = |entity| actors.get(entity).ok().map(|(_, at)| *at);
            let pose = reel
                .shots
                .get(shot)
                .and_then(|shot| shot_pose(&engine, shot, local, &stands, None));
            if let Some(pose) = pose {
                editor.look_through(&pose, dimension.0);
            }
        }
    }
    if editor.reel.graded || !weights.is_empty() {
        editor.reel.graded = !weights.is_empty();
        if volumes.weight != weights {
            volumes.weight = weights;
        }
    }
}

/// Tells the editor where the camera is once it has come to rest.
pub fn settle(engine: NonSend<Engine>, mut editor: ResMut<SceneEditor>, dimension: Res<Dimension>) {
    if editor.reel.view.is_none() || !editing(&engine, &editor) {
        return;
    }
    let editor = editor.as_mut();
    let now = Some(editor.scene_camera(dimension.0));
    let still = editor.reel.last == now && editor.nav.is_none() && !editor.reel_playing();
    editor.reel.last = now;
    if still
        && editor.reel.told != now
        && let Some(camera) = now
    {
        editor.reel.told = now;
        editor.outbox.push(RuntimeMessage::SceneCamera(camera));
    }
}

/// Draws the open reel's camera moves: every shot's path, the picked shot's
/// keys as cameras, and the camera at the playhead.
pub(super) fn draw(
    lines: &mut Gizmos,
    handles: &mut Gizmos<HandleGizmos>,
    engine: &Engine,
    editor: &SceneEditor,
    mode: Mode,
    stands: &dyn Fn(Entity) -> Option<Transform>,
) {
    let Some(view) = editor.reel.view.as_ref().filter(|view| !view.follow) else {
        return;
    };
    let Some(reel) = open(engine, view) else {
        return;
    };
    for (index, shot) in reel.shots.iter().enumerate() {
        let picked = view.shot == Some(index);
        let trail = shot.trail(48).into_iter().map(Vec3::from);
        if !picked {
            lines.linestrip(trail, PATH.with_alpha(0.3));
            continue;
        }
        handles.linestrip(trail, PATH);
        for (k, key) in shot.path.iter().enumerate() {
            let shown = (0.0..=shot.dur).contains(&key.at);
            if let Some(pose) = shot_pose(engine, shot, key.at, stands, None).filter(|_| shown) {
                let color = if view.key == Some(k) { HOVER } else { PATH };
                draw_camera(handles, &pose, mode, color);
            }
        }
    }
    let (index, local) = reel.shot_at(view.time);
    let pose = |shot: &Shot| shot_pose(engine, shot, local, stands, None);
    if let Some(pose) = reel.shots.get(index).and_then(pose) {
        draw_camera(handles, &pose, mode, PLAYHEAD);
    }
}

fn draw_camera(handles: &mut Gizmos<HandleGizmos>, pose: &CameraPose, mode: Mode, color: Color) {
    let at = Vec3::from(pose.position);
    if mode == Mode::TwoD {
        let edge = Isometry3d::from_translation(at.with_z(0.0));
        handles.rect(edge, Vec2::new(16.0, 9.0) / 9.0 * DEPTH_2D, color);
        handles.cross(edge, DEPTH_2D * 0.25, color);
        return;
    }
    let rotation = Quat::from_array(pose.rotation);
    frustum(at, rotation, pose.fov.unwrap_or(FOV), DEPTH, |a, b| {
        handles.line(a, b, color);
    });
}

/// The lines of a camera: its corners out to `depth` at 16:9, and a tick
/// for which way is up.
pub(super) fn frustum(
    at: Vec3,
    rotation: Quat,
    fov: f32,
    depth: f32,
    mut line: impl FnMut(Vec3, Vec3),
) {
    let h = depth * (fov.to_radians() / 2.0).tan();
    let w = h * 16.0 / 9.0;
    let corners =
        [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| at + rotation * Vec3::new(x, y, -depth));
    for (i, corner) in corners.into_iter().enumerate() {
        line(at, corner);
        line(corner, corners[(i + 1) % 4]);
    }
    let top = (corners[2] + corners[3]) / 2.0;
    line(top, top + rotation * Vec3::Y * depth * 0.25);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::cinematic::PathKey;

    fn key(at: f32, x: f32, roll: f32) -> PathKey {
        PathKey {
            at,
            pos: [x, 2.0, 8.0],
            look: [x, 2.0, 0.0],
            roll,
            fov: Some(40.0),
        }
    }

    fn app() -> App {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project.world.cutscenes = vec![Cutscene {
            name: "Opener".into(),
            shots: vec![Shot {
                dur: 4.0,
                path: vec![key(0.0, 0.0, 0.0), key(4.0, 10.0, 20.0)],
                ..Shot::default()
            }],
            ..Cutscene::default()
        }];
        let mut app = App::new();
        app.insert_engine(engine)
            .insert_resource(Dimension(Mode::ThreeD))
            .init_resource::<SceneEditor>()
            .init_resource::<VolumeRun>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, (follow, settle).chain());
        app
    }

    fn show(app: &mut App, view: Option<CutsceneView>) {
        app.world_mut()
            .resource_mut::<SceneEditor>()
            .show_reel(view);
    }

    fn at(time: f32) -> Option<CutsceneView> {
        Some(CutsceneView {
            name: "opener".into(),
            time,
            follow: true,
            ..CutsceneView::default()
        })
    }

    fn told(app: &mut App) -> Vec<SceneCamera> {
        let mut editor = app.world_mut().resource_mut::<SceneEditor>();
        std::mem::take(&mut editor.outbox)
            .into_iter()
            .filter_map(|message| match message {
                RuntimeMessage::SceneCamera(camera) => Some(camera),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn scrubbing_puts_the_view_on_the_shot_and_closing_gives_it_back() {
        let mut app = app();
        let own = app.world().resource::<SceneEditor>().fly;
        show(&mut app, at(4.0));
        app.update();
        app.update();
        app.update();
        // Reported once it stood still, in a key's own terms.
        let seen = told(&mut app);
        assert_eq!(seen.len(), 1);
        assert!(seen[0].following);
        assert!(Vec3::from(seen[0].position).abs_diff_eq(Vec3::new(10.0, 2.0, 8.0), 1e-3));
        assert!(Vec3::from(seen[0].look).abs_diff_eq(Vec3::new(10.0, 2.0, 0.0), 1e-3));
        assert!((seen[0].roll - 20.0).abs() < 1e-2);
        assert_eq!(seen[0].fov, 40.0);
        // The view turns exactly as the run's camera would.
        let editor = app.world().resource::<SceneEditor>();
        let reel = &app.world().non_send::<Engine>().project.world.cutscenes[0];
        let pose = blockloom_core::cinematic::sample_path(
            &reel.shots[0],
            4.0,
            [0.0; 3],
            [0.0, 0.0, 0.0, 1.0],
        );
        let rotation = Quat::from_array(pose.rotation);
        assert!(editor.fly.rotation().angle_between(rotation) < 1e-3);
        show(&mut app, None);
        app.update();
        let editor = app.world().resource::<SceneEditor>();
        assert_eq!(editor.fly.position, own.position);
        assert_eq!(editor.fly.fov, FOV);
        assert_eq!(editor.fly.roll, 0.0);
    }

    #[test]
    fn steering_takes_the_camera_where_the_shot_has_it() {
        let mut app = app();
        show(&mut app, at(0.0));
        app.update();
        {
            let mut editor = app.world_mut().resource_mut::<SceneEditor>();
            // A press that goes nowhere is a click, not a move.
            editor.nav = Some(Nav::Look);
            editor.steer_away(Vec2::ZERO, 0.0);
            assert!(editor.following());
            editor.steer_away(Vec2::new(4.0, 0.0), 0.0);
            assert!(!editor.following());
            editor.nav = None;
        }
        app.update();
        app.update();
        let seen = told(&mut app);
        let camera = seen.last().unwrap();
        assert!(!camera.following);
        assert_eq!(camera.fov, 40.0);
        assert!(Vec3::from(camera.position).abs_diff_eq(Vec3::new(0.0, 2.0, 8.0), 1e-3));
        // The editor hearing of it doesn't move the camera again.
        let mut view = at(0.0).unwrap();
        view.follow = false;
        show(&mut app, Some(view));
        app.update();
        let editor = app.world().resource::<SceneEditor>();
        assert_eq!(editor.fly.position.to_array(), camera.position);
    }

    #[test]
    fn playing_runs_to_the_end_and_a_run_stops_it() {
        let mut app = app();
        let mut view = at(3.0).unwrap();
        view.playing = true;
        show(&mut app, Some(view.clone()));
        let second = std::time::Duration::from_millis(600);
        for _ in 0..2 {
            app.world_mut()
                .resource_mut::<Time<Real>>()
                .advance_by(second);
            app.update();
        }
        let editor = app.world().resource::<SceneEditor>();
        assert!(!editor.reel_playing());
        assert_eq!(editor.reel.view.as_ref().unwrap().time, 4.0);
        show(&mut app, Some(view));
        app.world_mut().non_send_mut::<Engine>().running = true;
        app.update();
        assert!(!app.world().resource::<SceneEditor>().reel_playing());
    }
}
