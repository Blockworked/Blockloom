use super::*;
use crate::mesh_installation::{begin, query};
use crate::plugin_meshes::{
    MeshOp,
    tests::{app, cube, push, put},
};
use blockloom_plugin_api::mesh::{MaterialGroup, MeshMember, MeshSubmission};

fn member(name: &str, epoch: u64, rev: u64) -> MeshOp {
    let mut mesh = cube(name, [0.; 3], name == "stone");
    mesh.member = Some(MeshMember {
        incarnation: epoch,
        shape_revision: rev,
        grid_origin: [0.; 3],
        sockets: default(),
        center_of_mass: None,
    });
    if name == "stone/glass" {
        mesh.indices.extend([4, 6, 5, 4, 7, 6]);
        mesh.positions.extend(mesh.positions.clone());
        mesh.colors.extend(mesh.colors.clone());
        mesh.normals.extend(mesh.normals.clone());
        let mut named = MeshSubmission::from(mesh);
        named.material_groups = vec![
            MaterialGroup {
                vertices: 4,
                indices: 6,
                ..default()
            };
            2
        ];
        return MeshOp::Put {
            plugin: "p".into(),
            mesh: named,
        };
    }
    put(mesh)
}

fn request(epoch: u64, rev: u64, count: usize) -> Value {
    json!({"epoch":epoch,"group":"stone","revision":rev,"count":usize::from(count>0),"display":{"count":count,"cover":"near"}})
}

fn ask(epoch: u64, rev: u64, count: usize) -> Value {
    query("p", &request(epoch, rev, count)).unwrap()["display"].clone()
}

fn remove(name: &str) -> MeshOp {
    MeshOp::Remove {
        plugin: "p".into(),
        name: name.into(),
    }
}

fn init() -> (App, u64) {
    let mut app = app();
    app.init_resource::<Batch>()
        .add_systems(Update, collect.after(crate::plugin_meshes::sync));
    begin();
    let epoch = query("p", &json!({})).unwrap()["epoch"].as_u64().unwrap();
    DISPLAY.with_borrow_mut(|v| *v = Some(default()));
    (app, epoch)
}

fn batch(app: &App) -> &Batch {
    app.world().resource::<Batch>()
}

#[test]
fn old_uploads_hidden_groups_and_empty_replacements_are_never_guessed() {
    let (mut app, epoch) = init();
    assert_eq!(ask(epoch, 1, 2)["status"], "pending");
    push(
        &mut app,
        vec![
            member("stone", epoch, 1),
            member("stone/glass", epoch, 1),
            member("stone2", epoch, 2),
        ],
    );
    let old = Batch(batch(&app).0.clone());
    assert_eq!(old.0.len(), 1);
    assert_eq!(old.0[0].draws.len(), 3);
    let last = old.0[0].draws[2].0;
    old.acknowledge(1, |id, _| *id != last);
    assert_eq!(ask(epoch, 1, 2)["status"], "pending");
    old.acknowledge(2, |_, _| true);
    assert_eq!(ask(epoch, 1, 2)["frame"], 2);
    // Even a relight with the same collider revision swaps the render assets.
    push(&mut app, vec![member("stone/glass", epoch, 1)]);
    old.acknowledge(3, |_, _| true);
    assert_eq!(ask(epoch, 1, 2)["status"], "pending");
    batch(&app).acknowledge(4, |_, _| true);
    assert_eq!(ask(epoch, 1, 2)["frame"], 4);
    let hide = |visible| MeshOp::Visibility {
        plugin: "p".into(),
        name: "stone/glass".into(),
        visible,
    };
    push(&mut app, vec![hide(false)]);
    assert_eq!(ask(epoch, 1, 2)["status"], "hidden");
    push(&mut app, vec![hide(true), member("stone", epoch, 2)]);
    assert_eq!(ask(epoch, 1, 2)["status"], "mismatch");
    assert_eq!(ask(epoch, 2, 2)["status"], "pending");
    app.update();
    assert_eq!(ask(epoch, 2, 2)["status"], "mismatch");
    push(&mut app, vec![member("stone/glass", epoch, 2)]);
    batch(&app).acknowledge(7, |_, _| true);
    assert_eq!(ask(epoch, 2, 2)["frame"], 7);
    assert_eq!(ask(epoch, 3, 0)["status"], "pending");
    app.world_mut()
        .resource_mut::<PluginMeshes>()
        .handoffs
        .slots
        .insert(("p".into(), "near".into()), default());
    push(&mut app, vec![remove("stone"), remove("stone/glass")]);
    assert_eq!(ask(epoch, 3, 0)["status"], "held");
    app.world_mut()
        .resource_mut::<PluginMeshes>()
        .handoffs
        .slots
        .clear();
    app.update();
    assert_eq!(ask(epoch, 3, 0)["status"], "pending");
    assert_eq!(batch(&app).0.len(), 1);
    assert!(batch(&app).0[0].draws.is_empty());
    batch(&app).acknowledge(9, |_, _| panic!("empty replacement"));
    assert_eq!(ask(epoch, 3, 0)["frame"], 9);
    begin();
    assert!(ask(epoch, 3, 0).is_null());
    assert_eq!(ask(epoch + 1, 3, 0)["status"], "pending");
}

#[test]
fn idle_queries_expire_and_bad_or_excessive_queries_cannot_grow_the_queue() {
    let (mut app, epoch) = init();
    DISPLAY.with_borrow_mut(|v| *v = None);
    assert_eq!(ask(epoch, 1, 0)["status"], "unavailable");
    DISPLAY.with_borrow_mut(|v| *v = Some(default()));
    assert!(query("p", &request(epoch, 1, MAX_PER_GROUP + 1)).is_err());
    for n in 0..MAX_GROUPS {
        let mut q = request(epoch, 1, 0);
        q["group"] = json!(format!("tile/{n}"));
        assert_eq!(query("p", &q).unwrap()["display"]["status"], "pending");
    }
    assert_eq!(ask(epoch, 1, 0)["status"], "busy");
    app.update();
    assert_eq!(batch(&app).0.len(), MAX_GROUPS);
    for _ in 0..KEEP_FRAMES {
        app.update();
    }
    assert!(batch(&app).0.is_empty());
    assert_eq!(ask(epoch, 1, 0)["status"], "pending");
}

#[test]
fn physics_and_renderer_can_finish_in_either_order() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let engine = crate::engine::Engine::new(rx, blockloom_core::scene::Mode::ThreeD);
    let mut app = crate::simulation::headless(engine, blockloom_core::scene::Mode::ThreeD, false);
    app.init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Batch>()
        .add_systems(Update, (crate::plugin_meshes::sync, collect).chain());
    app.update();
    begin();
    DISPLAY.with_borrow_mut(|d| *d = Some(default()));
    let epoch = query("p", &json!({})).unwrap()["epoch"].as_u64().unwrap();
    let read = |rev, count| {
        let response = query("p", &request(epoch, rev, count)).unwrap();
        (
            response["ready"] == true,
            response["display"]["status"] == "ready",
        )
    };
    assert_eq!(read(1, 1), (false, false));
    push(&mut app, vec![member("stone", epoch, 1)]);
    batch(&app).acknowledge(5, |_, _| true);
    assert_eq!(read(1, 1), (false, true));
    app.update();
    assert_eq!(read(1, 1), (true, true));
    assert_eq!(read(2, 1), (false, false));
    push(&mut app, vec![member("stone", epoch, 2)]);
    app.update();
    assert_eq!(read(2, 1), (true, false));
    batch(&app).acknowledge(7, |_, _| true);
    assert_eq!(read(2, 1), (true, true));
    push(&mut app, vec![member("stone", epoch, 1)]);
    assert_eq!(read(2, 1), (true, true));
    assert_eq!(read(3, 0), (false, false));
    push(&mut app, vec![remove("stone")]);
    batch(&app).acknowledge(8, |_, _| true);
    assert_eq!(read(3, 0), (false, true));
    app.update();
    assert_eq!(read(3, 0), (true, true));
}
