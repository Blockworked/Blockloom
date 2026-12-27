use super::*;
use crate::plugin_meshes::{
    MeshOp,
    tests::{app, count, cube, push, put},
};
use bevy_rapier3d::prelude::Collider;

fn harness() -> App {
    let mut app = app();
    app.world_mut()
        .resource_mut::<PluginMeshes>()
        .handoffs
        .active = true;
    app.init_resource::<Bridge>()
        .add_systems(Update, finish.after(crate::plugin_meshes::sync));
    app
}

#[test]
#[ignore = "needs a GPU or lavapipe"]
fn readback_has_no_empty_frame_while_near_and_far_trade_places() {
    use crate::engine::{Engine, InsertEngine};
    use bevy::render::{
        gpu_readback::{Readback, ReadbackComplete},
        render_resource::{TextureFormat, TextureUsages},
    };
    let mut app = crate::plugin_arrays::tests::offscreen(register);
    let (_, rx) = std::sync::mpsc::channel();
    app.insert_engine(Engine::new(rx, blockloom_core::scene::Mode::ThreeD))
        .add_systems(Update, crate::plugin_meshes::sync);
    let mut image = Image::new_target_texture(64, 64, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut().spawn((
        Camera3d::default(),
        bevy::camera::RenderTarget::from(target.clone()),
        Msaa::Off,
        Transform::from_xyz(0., 3., 0.).looking_at(Vec3::ZERO, Vec3::Z),
    ));
    app.world_mut().spawn((
        DirectionalLight {
            illuminance: 10_000.,
            ..default()
        },
        Transform::from_xyz(0., 5., 0.).looking_at(Vec3::ZERO, Vec3::Z),
    ));
    let stream = Arc::new(Mutex::new(Vec::<i16>::new()));
    let pixels = stream.clone();
    app.world_mut()
        .spawn(Readback::texture(target))
        .observe(move |event: On<ReadbackComplete>| {
            let i = (32 * 64 + 32) * 4;
            pixels
                .lock()
                .unwrap()
                .push(i16::from(event.data[i]) - i16::from(event.data[i + 2]));
        });
    let surface = |near| {
        let mut mesh = cube(if near { "near" } else { "far" }, [-0.5, 0., -0.5], near);
        mesh.member = Some(blockloom_plugin_api::mesh::MeshMember {
            incarnation: 7,
            shape_revision: 3,
            grid_origin: [0.; 3],
            sockets: default(),
            center_of_mass: None,
        });
        mesh.colors = if near {
            [1., 0., 0., 1.]
        } else {
            [0., 0., 1., 1.]
        }
        .repeat(4);
        put(mesh)
    };
    let advance = |app: &mut App, n| {
        for _ in 0..n {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    push(&mut app, vec![surface(true)]);
    advance(&mut app, 24);
    stream.lock().unwrap().clear();
    #[cfg(feature = "plugins")]
    let check = |name: &str, count: usize| {
        probe::query(
            "p",
            name,
            7,
            3,
            &serde_json::json!({"count":count,"cover":"west"}),
        )
        .unwrap()
    };
    for (old, new, near) in [("near", "far", false), ("far", "near", true)] {
        #[cfg(feature = "plugins")]
        for (name, n) in [(old, 0), (new, 1)] {
            assert_eq!(check(name, n)["status"], "pending");
        }
        push(&mut app, vec![change(Phase::Hold, &[old]), remove(old)]);
        advance(&mut app, 5);
        #[cfg(feature = "plugins")]
        for (name, n) in [(old, 0), (new, 1)] {
            assert_eq!(check(name, n)["status"], "held");
        }
        push(&mut app, vec![surface(near), change(Phase::Show, &[new])]);
        advance(&mut app, 12);
        #[cfg(feature = "plugins")]
        for (name, n) in [(old, 0), (new, 1)] {
            let draw = check(name, n);
            assert_eq!(draw["status"], "ready", "{draw}");
            assert!(draw["frame"].as_u64().unwrap() > 0);
        }
        assert_eq!(count::<With<Collider>>(&mut app), usize::from(near));
    }
    let data = stream.lock().unwrap();
    assert!(
        data.len() > 24 && data.iter().all(|v| v.abs() > 70),
        "{data:?}"
    );
    let mut colors = data.iter().map(|v| v.signum()).collect::<Vec<_>>();
    colors.dedup();
    assert_eq!(colors, [1, -1, 1], "{data:?}");
    let stats = app.world().resource::<PluginMeshes>().handoffs.stats["p"];
    assert_eq!((stats.held, stats.shown, stats.pending), (2, 2, 0));
}

fn remove(name: &str) -> MeshOp {
    MeshOp::Remove {
        plugin: "p".into(),
        name: name.into(),
    }
}

fn change(phase: Phase, names: &[&str]) -> MeshOp {
    MeshOp::Handoff {
        plugin: "p".into(),
        change: MeshHandoff {
            group: "west".into(),
            phase,
            names: names.iter().map(|s| s.to_string()).collect(),
        },
    }
}

fn visible(app: &mut App) -> Vec<i32> {
    let mut xs = app
        .world_mut()
        .query::<(&Transform, &Mesh3d, &Visibility)>()
        .iter(app.world())
        .filter(|(_, _, v)| **v != Visibility::Hidden)
        .map(|(t, _, _)| t.translation.x as i32)
        .collect::<Vec<_>>();
    xs.sort();
    xs
}

fn ready(app: &App) {
    for entry in app
        .world()
        .resource::<Bridge>()
        .0
        .lock()
        .unwrap()
        .values_mut()
    {
        entry.ready = true;
    }
}

#[test]
fn wait_for_the_actual_assets_without_retaining_a_collider() {
    let mut app = harness();
    push(&mut app, vec![put(cube("near", [1., 0., 0.], true))]);
    assert_eq!(count::<With<Collider>>(&mut app), 1);
    push(
        &mut app,
        vec![change(Phase::Hold, &["near"]), remove("near")],
    );
    assert_eq!(count::<With<Collider>>(&mut app), 0);
    assert_eq!(visible(&mut app), [1]);
    push(
        &mut app,
        vec![
            put(cube("a", [2., 0., 0.], false)),
            change(Phase::Stage, &["a"]),
        ],
    );
    ready(&app);
    app.update();
    assert_eq!(visible(&mut app), [1]);
    push(
        &mut app,
        vec![
            put(cube("b", [3., 0., 0.], false)),
            change(Phase::Show, &["a", "b"]),
        ],
    );
    assert_eq!(visible(&mut app), [1]);
    ready(&app);
    push(&mut app, vec![put(cube("b", [4., 0., 0.], false))]);
    assert_eq!(
        visible(&mut app),
        [1],
        "the previous upload cannot release its replacement"
    );
    ready(&app);
    app.update();
    assert_eq!(visible(&mut app), [2, 4]);
    assert_eq!(count::<With<Mesh3d>>(&mut app), 2);
    let live = app.world().resource::<PluginMeshes>();
    assert_eq!(live.handoffs.stats["p"].shown, 1);
    assert_eq!(live.handoffs.words, 0);
    assert_eq!(live.handoffs.surfaces, 0);
}

#[test]
fn reverse_before_upload_then_cancel_and_clear() {
    let mut app = harness();
    push(&mut app, vec![put(cube("far", [1., 0., 0.], false))]);
    push(
        &mut app,
        vec![
            change(Phase::Hold, &["far"]),
            remove("far"),
            put(cube("near", [2., 0., 0.], true)),
            change(Phase::Show, &["near"]),
        ],
    );
    assert_eq!(count::<With<Collider>>(&mut app), 1);
    assert_eq!(visible(&mut app), [1]);
    ready(&app);
    push(
        &mut app,
        vec![
            change(Phase::Hold, &["near"]),
            remove("near"),
            put(cube("far", [3., 0., 0.], false)),
            change(Phase::Show, &["far"]),
        ],
    );
    assert_eq!(visible(&mut app), [1]);
    push(&mut app, vec![change(Phase::Show, &[])]);
    assert_eq!(visible(&mut app), [3]);
    push(
        &mut app,
        vec![change(Phase::Hold, &["far"]), remove("far"), MeshOp::Clear],
    );
    assert!(visible(&mut app).is_empty());
    assert_eq!(count::<With<Mesh3d>>(&mut app), 0);
    assert!(
        app.world()
            .resource::<Bridge>()
            .0
            .lock()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn stalled_uploads_are_bounded_and_a_hidden_mesh_stays_hidden() {
    let mut app = harness();
    push(
        &mut app,
        vec![
            put(cube("far", [1., 0., 0.], false)),
            change(Phase::Hold, &["far"]),
            remove("far"),
            put(cube("near", [2., 0., 0.], true)),
            change(Phase::Show, &["near"]),
            MeshOp::Visibility {
                plugin: "p".into(),
                name: "near".into(),
                visible: false,
            },
        ],
    );
    assert_eq!(visible(&mut app), [1]);
    for _ in 0..MAX_FRAMES {
        app.update();
    }
    assert!(visible(&mut app).is_empty());
    assert_eq!(count::<With<Mesh3d>>(&mut app), 1);
    assert_eq!(
        app.world().resource::<PluginMeshes>().handoffs.stats["p"].timed_out,
        1
    );
}
