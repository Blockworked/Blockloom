use super::*;
use crate::engine::InsertEngine;
use bevy::camera::{PerspectiveProjection, RenderTargetInfo};
use blockloom_core::components::ActorComponent;
use blockloom_core::luminous::{GlowEvent, LuminousBody};
use blockloom_core::project::{Actor, Project};

const MIDDLE: Vec2 = Vec2::new(480.0, 360.0);

/// A moon of radius 10, 40 m ahead of the scene view, with a glow that has
/// nothing drawn yet.
fn moon(brush: GlowBrush, edit: impl FnOnce(&mut LuminousBody)) -> (App, String) {
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    let mut project = Project::starter("Scene", Mode::ThreeD);
    project.actors.clear();
    let look = Visual::Sphere {
        color: String::new(),
        radius: 10.0,
    };
    let mut moon = Actor::new("Moon", look);
    let mut body = LuminousBody {
        events: vec![GlowEvent {
            strokes: Vec::new(),
            ..GlowEvent::default()
        }],
        ..LuminousBody::default()
    };
    edit(&mut body);
    body.normalize();
    moon.components.insert(ActorComponent::LuminousBody {
        body: Box::new(body),
    });
    let id = project.add_actor(moon);
    engine.project = project;

    let mut app = App::new();
    app.insert_resource(Time::<Real>::default());
    app.insert_resource(Dimension(Mode::ThreeD));
    app.init_resource::<UiScale>();
    let mut editor = SceneEditor {
        selected: Some(id.clone()),
        ..SceneEditor::default()
    };
    editor.look(Vec3::new(0.0, 0.0, -40.0), Vec3::ZERO, Some(60.0));
    editor.view.tool = SceneTool::Glow;
    editor.view.glow.brush = brush;
    editor.view.glow.width = 4.0;
    app.insert_resource(editor);
    let lens = PerspectiveProjection {
        fov: 60f32.to_radians(),
        aspect_ratio: 960.0 / 720.0,
        ..default()
    };
    let mut camera = Camera::default();
    camera.computed.clip_from_view = bevy::camera::CameraProjection::get_clip_from_view(&lens);
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(960, 720),
        scale_factor: 1.0,
    });
    app.world_mut().spawn((WorldCamera, camera));
    let pose = Transform::default();
    let entity = (app.world_mut())
        .spawn((
            ActorId(id.clone()),
            pose,
            PhysicsPose(pose),
            PrevPose(pose),
            Visibility::Inherited,
        ))
        .id();
    engine.entities.insert(id.clone(), entity);
    app.insert_engine(engine);
    app.add_systems(Update, interact);
    (app, id)
}

fn button(down: bool, at: Vec2) -> PreviewInput {
    PreviewInput::MouseButton {
        button: 0,
        down,
        x: at.x,
        y: at.y,
        w: 960.0,
        h: 720.0,
    }
}

fn to(at: Vec2) -> PreviewInput {
    PreviewInput::MouseMove {
        x: at.x,
        y: at.y,
        w: 960.0,
        h: 720.0,
    }
}

/// Presses, goes through the places and lets go at the last, a frame each.
fn drag(app: &mut App, path: &[Vec2]) {
    let input = |app: &mut App, input: PreviewInput| {
        app.world_mut().non_send_mut::<Engine>().preview_inputs = vec![input];
        app.update();
    };
    input(app, button(true, path[0]));
    for at in &path[1..] {
        input(app, to(*at));
    }
    input(app, button(false, path[path.len() - 1]));
}

fn strokes(app: &App, id: &str) -> Vec<Stroke> {
    let engine = app.world().non_send::<Engine>();
    let body = engine.actor(id).unwrap().components.luminous().unwrap();
    body.events[0].strokes.clone()
}

fn told(app: &App) -> Vec<RuntimeMessage> {
    app.world().resource::<SceneEditor>().outbox.clone()
}

#[test]
fn a_click_lays_a_spot_where_the_pointer_is() {
    let (mut app, id) = moon(GlowBrush::Paint, |body| body.period = 0.0);
    drag(&mut app, &[MIDDLE]);
    let made = strokes(&app, &id);
    assert_eq!(made.len(), 1);
    // The view stands before its front.
    assert_eq!(made[0].points, [[0.0, 0.0]]);
    assert_eq!((made[0].width, made[0].erase), (4.0, false));
    let [
        RuntimeMessage::GlowShaped {
            glow, was, strokes, ..
        },
    ] = &told(&app)[..]
    else {
        panic!("{:?}", told(&app));
    };
    assert_eq!((glow.as_str(), was.len(), strokes), ("glow1", 0, &made));
}

#[test]
fn a_drag_lays_a_line_and_keeps_only_its_bends() {
    let (mut app, id) = moon(GlowBrush::Paint, |body| body.period = 0.0);
    let path: Vec<Vec2> = (0..=40)
        .map(|i| MIDDLE + Vec2::new(-60.0 + 3.0 * i as f32, 0.0))
        .collect();
    drag(&mut app, &path);
    let made = strokes(&app, &id);
    assert_eq!(made.len(), 1);
    assert!((2..=3).contains(&made[0].points.len()), "{made:?}");
    let (first, last) = (made[0].points[0], made[0].points[made[0].points.len() - 1]);
    // As on a map, east is to the right.
    assert!(first[1] < -5.0 && last[1] > 5.0, "{made:?}");
    assert!(first[0].abs() < 0.1);
}

#[test]
fn it_is_laid_where_the_body_has_turned_to() {
    let (mut app, id) = moon(GlowBrush::Erase, |body| {
        (body.period, body.phase) = (100.0, 0.0);
    });
    app.world_mut()
        .resource_mut::<SceneEditor>()
        .view
        .glow
        .clock = Some(25.0);
    drag(&mut app, &[MIDDLE]);
    let made = strokes(&app, &id);
    assert!(made[0].erase);
    // A quarter on, what stood west of its front has come round.
    assert!((made[0].points[0][1] + 90.0).abs() < 0.1, "{made:?}");
}

#[test]
fn points_are_dragged_and_added() {
    let (mut app, id) = moon(GlowBrush::Points, |body| {
        body.period = 0.0;
        body.events[0].strokes = vec![Stroke {
            points: vec![[0.0, 0.0], [0.0, -20.0]],
            width: 2.0,
            ..Stroke::default()
        }];
    });
    drag(&mut app, &[MIDDLE, MIDDLE - Vec2::Y * 30.0]);
    let made = strokes(&app, &id);
    assert!(made[0].points[0][0] > 5.0, "{made:?}");
    assert_eq!(made[0].points[1], [0.0, -20.0]);
    // Beside them all the line goes on.
    drag(&mut app, &[MIDDLE + Vec2::Y * 50.0]);
    let made = strokes(&app, &id);
    assert_eq!(made[0].points.len(), 3);
    assert!(made[0].points[2][0] < -5.0, "{made:?}");
    assert_eq!(told(&app).len(), 2);
}

#[test]
fn escape_puts_it_back_and_a_press_beside_the_body_is_not_the_tools() {
    let (mut app, id) = moon(GlowBrush::Paint, |body| body.period = 0.0);
    app.world_mut().non_send_mut::<Engine>().preview_inputs = vec![
        button(true, MIDDLE),
        to(MIDDLE + Vec2::X * 20.0),
        PreviewInput::Key {
            code: "Escape".into(),
            down: true,
        },
        button(false, MIDDLE),
    ];
    app.update();
    assert!(strokes(&app, &id).is_empty());
    drag(&mut app, &[Vec2::new(20.0, 20.0)]);
    assert!(strokes(&app, &id).is_empty());
    assert!(told(&app).is_empty(), "{:?}", told(&app));
}
