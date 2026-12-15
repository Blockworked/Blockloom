use super::{Action, Backend, Target, Value, json};
use crate::backend;
use std::path::Path;

fn isolated(test: impl FnOnce(&Backend, &Path)) {
    const CHILD: &str = "BLOCKLOOM_GPUI_PREFAB_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let root = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, root.path())
            .env("HOME", root.path())
            .env("BLOCKLOOM_DATA_DIR", root.path().join("data"))
            .current_dir(root.path())
            .status()
            .unwrap();
        assert!(result.success());
        return;
    };
    let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
    let projects = Path::new(&dir).join("projects");
    backend
        .dispatch(
            "create_project",
            json!({"name":"Links","mode":"TwoD","location":projects}),
        )
        .unwrap();
    test(&backend, &projects.join("Links"));
    backend.shutdown();
}

fn part<'a>(state: &'a Value, id: &Value, kind: &str) -> &'a Value {
    state["project"]["actors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == *id)
        .unwrap()["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["component"] == kind)
        .unwrap_or(&Value::Null)
}

#[test]
fn inspector_reverts_one_or_all_and_refuses_stale_requests() {
    isolated(|backend, dir| {
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        let state = || run("get_state", json!({}));
        let target = || Target::read(&state()).unwrap();
        let edit = |(cmd, args)| backend::dispatch(backend, &mut None, cmd, args);
        let source = run("add_actor", json!({"name":"Crate","shape":"Rect"}));
        let path = run("create_prefab", json!({"actorId":source}));
        let copy = run(
            "instantiate_prefab",
            json!({"path":path,"position":[175, 40, 0]}),
        );
        assert_eq!(target().scope["actorId"], copy);
        let color = part(&state(), &copy, "Look")["visual"]["color"].clone();
        let id = copy.as_str().unwrap();
        run(
            "set_property",
            json!({"target":format!("actor:{id}/Look"),"path":"visual.color","value":"#FA0022"}),
        );
        let stale = target().request(Action::RevertAll);
        run(
            "set_property",
            json!({"target":format!("actor:{id}/Render"),"path":"visible","value":false}),
        );
        assert!(edit(stale).is_err());
        assert!(edit(target().request(Action::Revert(String::new()))).is_err());
        assert_eq!(target().link.overrides, ["Look.visual", "Render.visible"]);

        edit(target().request(Action::Revert("Look.visual".into()))).unwrap();
        assert_eq!(part(&state(), &copy, "Look")["visual"]["color"], color);
        assert_eq!(target().link.overrides, ["Render.visible"]);
        assert_eq!(part(&state(), &copy, "Render")["visible"], false);
        edit(target().request(Action::RevertAll)).unwrap();
        assert!(target().link.overrides.is_empty());
        assert_eq!(
            part(&state(), &copy, "Place")["placement"]["position"][0],
            175.
        );
        run("undo", json!({}));
        run("select_actor", json!({"actorId":copy}));
        assert_eq!(target().link.overrides, ["Render.visible"]);
        let stale = target().request(Action::Apply);
        run("select_actor", json!({"actorId":source}));
        assert!(edit(stale).is_err());
        assert_eq!(part(&state(), &source, "Render")["visible"], true);
        let mut playing = state();
        playing["running"] = true.into();
        assert!(Target::read(&playing).is_none());

        run("save_project", json!({}));
        run("close_project", json!({}));
        run("open_project", json!({"path":dir}));
        run("select_actor", json!({"actorId":copy}));
        assert_eq!(target().link.overrides, ["Render.visible"]);
        edit(target().request(Action::Apply)).unwrap();
        assert!(target().link.overrides.is_empty());
        assert_eq!(part(&state(), &source, "Render")["visible"], false);
    });
}

#[test]
fn deleted_parts_restore_and_member_actions_affect_the_instance() {
    isolated(|backend, dir| {
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        let state = || run("get_state", json!({}));
        let target = || Target::read(&state()).unwrap();
        let edit = |action| {
            let (cmd, args) = target().request(action);
            backend::dispatch(backend, &mut None, cmd, args).unwrap();
        };
        let car = run("add_actor", json!({"name":"Car","shape":"Rect"}));
        let wheel = run("add_actor", json!({"name":"Wheel","shape":"Circle"}));
        run("move_actor", json!({"actorId":wheel,"parent":car}));
        let path = run("create_prefab", json!({"actorId":car}));
        let copy = run("instantiate_prefab", json!({"path":path}));
        let child = || {
            state()["project"]["actors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| {
                    a["components"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|c| c["prefab"]["instance"] == copy)
                })
                .unwrap()["id"]
                .clone()
        };
        let previous = child();
        run("remove_actor", json!({"actorId":previous}));
        let key = format!("removed:{}", wheel.as_str().unwrap());
        assert_eq!(target().link.overrides, [key.clone()]);
        edit(Action::Revert(key));
        let restored = child();
        assert_ne!(previous, restored);
        run("select_actor", json!({"actorId":restored}));
        assert_eq!(target().link.instance, copy.as_str().unwrap());
        let id = restored.as_str().unwrap();
        run(
            "set_property",
            json!({"target":format!("actor:{id}/Look"),"path":"visual.color","value":"#EE1212"}),
        );
        edit(Action::Apply);
        assert_eq!(part(&state(), &wheel, "Look")["visual"]["color"], "#EE1212");
        run("save_project", json!({}));
        run("close_project", json!({}));
        run("open_project", json!({"path":dir}));
        run("select_actor", json!({"actorId":restored}));
        assert_eq!(
            part(&state(), &restored, "Look")["visual"]["color"],
            "#EE1212"
        );
        edit(Action::Unpack);
        assert!(part(&state(), &copy, "Prefab").is_null());
        assert!(part(&state(), &restored, "Prefab").is_null());
        assert!(!part(&state(), &wheel, "Prefab").is_null());
    });
}

#[test]
fn failed_prefab_reads_leave_source_and_overrides_intact() {
    isolated(|backend, dir| {
        let run = |cmd, args| backend.dispatch(cmd, args).unwrap();
        let id = run("add_actor", json!({"name":"Ball","shape":"Circle"}));
        let path = run("create_prefab", json!({"actorId":id}));
        run(
            "set_property",
            json!({"target":format!("actor:{}/Render",id.as_str().unwrap()),"path":"visible","value":false}),
        );
        let target = || Target::read(&run("get_state", json!({}))).unwrap();
        assert_eq!(target().link.overrides, ["Render.visible"]);
        let file = dir.join(path.as_str().unwrap());
        std::fs::write(&file, b"damaged").unwrap();
        // Exercise the shared commands directly, outside the inspector's checks.
        for command in ["revert_prefab", "apply_prefab"] {
            assert!(backend.dispatch(command, json!({"actorId":id})).is_err());
            assert_eq!(std::fs::read(&file).unwrap(), b"damaged");
            assert_eq!(target().link.overrides, ["Render.visible"]);
        }
        let (cmd, args) = target().request(Action::Apply);
        assert!(backend::dispatch(backend, &mut None, cmd, args).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"damaged");
        std::fs::remove_file(&file).unwrap();
        let (cmd, args) = target().request(Action::Apply);
        backend::dispatch(backend, &mut None, cmd, args).unwrap();
        assert!(file.is_file());
        assert!(target().link.overrides.is_empty());
    });
}
